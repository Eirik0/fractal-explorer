import assert from "node:assert/strict";
import { after, before, describe, it } from "node:test";

import { type Browser } from "playwright-core";

import {
  blockServiceWorkerRegistration,
  launchHeadlessBrowser,
} from "./testing/browser_launcher.ts";
import {
  type RunningFractalServer,
  type RunningStaticWebServer,
  startFractalServer,
  startStaticWebServer,
} from "./testing/host_fixtures.ts";
import { attachPageTelemetry } from "./testing/page_telemetry.ts";
import { waitForExplorerBootAndSettle, waitForExplorerMounted } from "./testing/wait_conditions.ts";

const DESKTOP_VIEWPORT = { width: 1280, height: 720 };
const MOBILE_VIEWPORT = { width: 375, height: 667 };
const COMPACT_MOBILE_VIEWPORT = { width: 375, height: 480 };

void describe("Headless browser E2E layout and accessibility geometry", () => {
  let browser: Browser | undefined = undefined;
  let fractalServer: RunningFractalServer | undefined = undefined;
  let staticWebServer: RunningStaticWebServer | undefined = undefined;

  before(async () => {
    const [browserResult, serverResult, webServerResult] = await Promise.allSettled([
      launchHeadlessBrowser(),
      startFractalServer(),
      startStaticWebServer(),
    ]);
    if (browserResult.status === "fulfilled") {
      browser = browserResult.value;
    }
    if (serverResult.status === "fulfilled") {
      fractalServer = serverResult.value;
    }
    if (webServerResult.status === "fulfilled") {
      staticWebServer = webServerResult.value;
    }
    const firstFailure = [browserResult, serverResult, webServerResult].find(
      (result): result is PromiseRejectedResult => result.status === "rejected",
    );
    if (firstFailure) {
      throw firstFailure.reason;
    }
  });

  after(async () => {
    await Promise.allSettled([browser?.close(), fractalServer?.stop(), staticWebServer?.stop()]);
  });

  void it("preserves desktop layout bounds, WAI-ARIA tab keyboard navigation, and <dialog> modal focus restoration", async () => {
    assert.ok(browser && fractalServer);
    const context = await browser.newContext({ viewport: DESKTOP_VIEWPORT });
    try {
      const page = await context.newPage();
      const telemetry = await attachPageTelemetry(page);

      await page.goto(fractalServer.launchUrl, { waitUntil: "domcontentloaded" });
      await waitForExplorerBootAndSettle(page);

      const overflow = await page.evaluate(() => ({
        scrollWidth: document.documentElement.scrollWidth,
        innerWidth: globalThis.innerWidth,
      }));
      assert.ok(
        overflow.scrollWidth <= overflow.innerWidth,
        `Desktop horizontal overflow: scrollWidth=${overflow.scrollWidth.toString()} > innerWidth=${overflow.innerWidth.toString()}`,
      );

      await page.locator("#settings-button").click();
      await page.locator("#settings-pane:not(.hidden)").waitFor();
      await page.locator("#fractal-tab-button").focus();
      await page.keyboard.press("ArrowRight");
      assert.equal(await page.locator("#render-tab-button").getAttribute("aria-selected"), "true");
      assert.equal(
        await page.locator("#fractal-tab-button").getAttribute("aria-selected"),
        "false",
      );
      assert.equal(
        await page.locator("#render-tab").evaluate(element => element.classList.contains("hidden")),
        false,
      );
      await page.locator("#settings-button").click();

      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel:not(.hidden)").waitFor();
      const diagnosticsBox = await page.locator("#diagnostics-panel").boundingBox();
      assert.ok(diagnosticsBox);
      assert.ok(
        diagnosticsBox.x >= 0 && diagnosticsBox.x + diagnosticsBox.width <= DESKTOP_VIEWPORT.width,
      );
      assert.ok(
        diagnosticsBox.y >= 60
          && diagnosticsBox.y + diagnosticsBox.height <= DESKTOP_VIEWPORT.height,
      );
      assert.equal(await page.locator(".diagnostics-body").getAttribute("tabindex"), "0");
      assert.equal(await page.locator(".diagnostics-body").getAttribute("role"), "group");
      await page.locator("#diagnostics-button").click();

      await page.locator("#help-button").focus();
      await page.locator("#help-button").click();
      await page.locator("#shortcuts-dialog[open]").waitFor();
      const modalState = await page.evaluate(() => {
        const dialog = document.querySelector<HTMLDialogElement>("#shortcuts-dialog");
        return {
          open: dialog?.open ?? false,
          matchesModal: dialog?.matches(":modal") ?? false,
        };
      });
      assert.deepEqual(modalState, { open: true, matchesModal: true });

      await page.keyboard.press("Escape");
      await page.waitForFunction(() => {
        const dialog = document.querySelector<HTMLDialogElement>("#shortcuts-dialog");
        return Boolean(dialog && !dialog.open);
      });
      assert.equal(
        await page.evaluate(() => document.activeElement?.id ?? ""),
        "help-button",
        "Closing #shortcuts-dialog with Escape must restore focus to #help-button",
      );

      await telemetry.assertZeroIssues("desktop layout and a11y");
    } finally {
      await context.close();
    }
  });

  void it("renders mobile 375x667 peek-sheet, lifts .status-bar with bounded alert width, scrolls .diagnostics-body via keyboard, and restores dialog focus", async () => {
    assert.ok(browser && staticWebServer);
    const context = await browser.newContext({
      viewport: MOBILE_VIEWPORT,
    });
    try {
      const page = await context.newPage();
      await blockServiceWorkerRegistration(page);
      const telemetry = await attachPageTelemetry(page);

      await page.goto(staticWebServer.url, { waitUntil: "domcontentloaded" });
      await waitForExplorerMounted(page);
      await page.locator(".status-bar-notice:not(.hidden)").waitFor();

      const assertNoHorizontalOverflow = async (phase: string): Promise<void> => {
        const metrics = await page.evaluate(() => ({
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: globalThis.innerWidth,
        }));
        assert.ok(
          metrics.scrollWidth <= metrics.innerWidth,
          `${phase}: mobile horizontal overflow (${metrics.scrollWidth.toString()} > ${metrics.innerWidth.toString()})`,
        );
      };

      await assertNoHorizontalOverflow("mobile initial boot");

      await page.locator("#presets-button").click();
      await page.locator("#presets-panel:not(.hidden)").waitFor();
      assert.equal(
        await page.evaluate(() => document.body.classList.contains("hud-panel-open")),
        true,
      );

      const presetsBox = await page.locator("#presets-panel").boundingBox();
      const statusBarBox = await page.locator("#status-bar").boundingBox();
      const alertsBox = await page.locator(".status-bar-alerts").boundingBox();
      assert.ok(presetsBox && statusBarBox && alertsBox);

      assert.ok(
        Math.abs(presetsBox.width - MOBILE_VIEWPORT.width) <= 2,
        `Expected full-width mobile peek-sheet, got width=${presetsBox.width.toString()}`,
      );
      assert.ok(
        Math.abs(presetsBox.y + presetsBox.height - MOBILE_VIEWPORT.height) <= 2,
        `Expected mobile peek-sheet anchored to bottom edge, got bottom=${(presetsBox.y + presetsBox.height).toString()}`,
      );
      const heightRatio = presetsBox.height / MOBILE_VIEWPORT.height;
      assert.ok(
        heightRatio >= 0.4 && heightRatio <= 0.5,
        `Expected ~45dvh peek-sheet height ratio, got ${heightRatio.toFixed(3)}`,
      );
      assert.ok(
        statusBarBox.y + statusBarBox.height <= presetsBox.y + 1,
        `Expected .status-bar lifted above mobile peek-sheet (statusBottom=${(statusBarBox.y + statusBarBox.height).toString()}, sheetTop=${presetsBox.y.toString()})`,
      );
      assert.ok(
        alertsBox.x >= 0 && alertsBox.x + alertsBox.width <= MOBILE_VIEWPORT.width,
        `Expected .status-bar-alerts bounded within 375px viewport (x=${alertsBox.x.toString()}, width=${alertsBox.width.toString()})`,
      );
      await assertNoHorizontalOverflow("mobile presets peek-sheet");

      await page.setViewportSize(COMPACT_MOBILE_VIEWPORT);
      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel:not(.hidden)").waitFor();
      await page.locator(".diagnostics-passes:not(.hidden)").waitFor();
      const scrollMetricsBefore = await page.locator(".diagnostics-body").evaluate(element => ({
        scrollHeight: element.scrollHeight,
        clientHeight: element.clientHeight,
        scrollTop: element.scrollTop,
      }));
      assert.ok(
        scrollMetricsBefore.scrollHeight > scrollMetricsBefore.clientHeight,
        `Expected .diagnostics-body to overflow vertically in compact mobile sheet (scrollHeight=${scrollMetricsBefore.scrollHeight.toString()}, clientHeight=${scrollMetricsBefore.clientHeight.toString()})`,
      );
      await page.locator(".diagnostics-body").focus();
      await page.keyboard.press("PageDown");
      await page.waitForFunction(() => {
        const body = document.querySelector<HTMLElement>(".diagnostics-body");
        return Boolean(body && body.scrollTop > 0);
      });
      await page.locator("#diagnostics-button").click();
      await page.setViewportSize(MOBILE_VIEWPORT);
      assert.equal(
        await page.evaluate(() => document.body.classList.contains("hud-panel-open")),
        false,
      );

      await page.locator("#help-button").focus();
      await page.locator("#help-button").click();
      await page.locator("#shortcuts-dialog[open]").waitFor();
      const dialogBox = await page.locator("#shortcuts-dialog").boundingBox();
      assert.ok(dialogBox);
      assert.ok(dialogBox.x >= 0 && dialogBox.x + dialogBox.width <= MOBILE_VIEWPORT.width);
      await assertNoHorizontalOverflow("mobile shortcuts dialog");

      await page.keyboard.press("Escape");
      await page.waitForFunction(() => {
        const dialog = document.querySelector<HTMLDialogElement>("#shortcuts-dialog");
        return Boolean(dialog && !dialog.open);
      });
      assert.equal(await page.evaluate(() => document.activeElement?.id ?? ""), "help-button");

      await telemetry.assertZeroIssues("mobile layout and a11y");
    } finally {
      await context.close();
    }
  });
});
