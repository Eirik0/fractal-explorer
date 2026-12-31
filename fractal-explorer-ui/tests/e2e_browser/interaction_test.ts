import assert from "node:assert/strict";
import { after, before, describe, it } from "node:test";

import { type Browser, type BrowserContext, type Page } from "playwright-core";

import { FRACTAL_JULIA, FRACTAL_MANDELBROT } from "../../src/core_protocol/protocol_api.ts";
import { launchHeadlessBrowser } from "./testing/browser_launcher.ts";
import {
  assertNonBlankFractalSample,
  captureViewportSample,
  computeChangedSampleRatio,
} from "./testing/canvas_oracle.ts";
import { type RunningFractalServer, startFractalServer } from "./testing/host_fixtures.ts";
import { attachPageTelemetry } from "./testing/page_telemetry.ts";
import {
  waitForAllImagesInContainerLoaded,
  waitForDiagnosticsFieldAndSettle,
  waitForExplorerBootAndSettle,
} from "./testing/wait_conditions.ts";

const DESKTOP_VIEWPORT = { width: 1280, height: 720 };
const DEFAULT_PASS_BADGE_COUNT = 10;
const COMPLEX_CENTER_PATTERN = /^-?\d+(?:\.\d+)? [+-] \d+(?:\.\d+)?i$/u;

void describe("Headless browser E2E interactions, fractal switching, and tab preemption", () => {
  let browser: Browser | undefined = undefined;

  before(async () => {
    browser = await launchHeadlessBrowser();
  });

  after(async () => {
    await browser?.close();
  });

  void it("exercises pan, wheel, marquee zoom, Diagnostics live readout, and R/P/D/? shortcuts", async () => {
    assert.ok(browser);
    let fractalServer: RunningFractalServer | undefined = undefined;
    let context: BrowserContext | undefined = undefined;
    try {
      fractalServer = await startFractalServer();
      context = await browser.newContext({ viewport: DESKTOP_VIEWPORT });
      const page = await context.newPage();
      const telemetry = await attachPageTelemetry(page);

      await page.goto(fractalServer.launchUrl, { waitUntil: "domcontentloaded" });
      await waitForExplorerBootAndSettle(page);
      const initialSample = await captureViewportSample(page);
      assertNonBlankFractalSample(initialSample, "initial Mandelbrot");

      await page.locator("#viewport-stage").focus();
      await page.keyboard.press("d");
      await page.locator("#diagnostics-panel:not(.hidden)").waitFor();
      assert.equal(await page.locator("#diagnostics-button").getAttribute("aria-expanded"), "true");

      const initialDiagnostics = await readDiagnosticsSnapshot(page);
      assert.match(initialDiagnostics.center, COMPLEX_CENTER_PATTERN);
      assert.ok(initialDiagnostics.scale.length > 0 && initialDiagnostics.scale !== "\u2014");
      assert.equal(initialDiagnostics.rotation, "0.0\u00b0");
      assert.equal(initialDiagnostics.resolution, "1280 \u00d7 720");
      assert.match(initialDiagnostics.renderStatus, /^Ready/u);
      assert.equal(initialDiagnostics.completedPasses, DEFAULT_PASS_BADGE_COUNT);

      await page.mouse.move(680, 360);
      await page.mouse.down();
      await page.mouse.move(900, 440, { steps: 8 });
      await page.mouse.up();
      const pannedCenter = await waitForDiagnosticsFieldAndSettle(page, {
        fieldSelector: ".diagnostics-center",
        predicate: "changed",
        expectedValue: initialDiagnostics.center,
      });
      assert.match(pannedCenter, COMPLEX_CENTER_PATTERN);
      await page.keyboard.press("d");
      await page.locator("#diagnostics-panel").waitFor({ state: "hidden" });
      const pannedSample = await captureViewportSample(page);
      assert.ok(
        computeChangedSampleRatio(initialSample, pannedSample) > 0.15,
        "Expected pan drag to visibly change composited viewport pixels",
      );

      await page.keyboard.press("d");
      await page.locator("#diagnostics-panel:not(.hidden)").waitFor();
      await page.mouse.move(740, 360);
      await page.mouse.wheel(0, -320);
      const wheelScale = await waitForDiagnosticsFieldAndSettle(page, {
        fieldSelector: ".diagnostics-scale",
        predicate: "changed",
        expectedValue: initialDiagnostics.scale,
      });
      await page.keyboard.press("d");
      await page.locator("#diagnostics-panel").waitFor({ state: "hidden" });
      const zoomedSample = await captureViewportSample(page);
      assert.ok(
        computeChangedSampleRatio(pannedSample, zoomedSample) > 0.1,
        "Expected wheel zoom to visibly change composited viewport pixels",
      );

      await page.keyboard.press("d");
      await page.locator("#diagnostics-panel:not(.hidden)").waitFor();
      await page.keyboard.down("Shift");
      await page.mouse.move(540, 240);
      await page.mouse.down();
      await page.mouse.move(820, 440, { steps: 6 });
      await page.locator(".marquee-overlay:not(.hidden)").waitFor();
      await page.mouse.up();
      await page.keyboard.up("Shift");
      await waitForDiagnosticsFieldAndSettle(page, {
        fieldSelector: ".diagnostics-scale",
        predicate: "changed",
        expectedValue: wheelScale,
      });

      await page.locator("#viewport-stage").focus();
      await page.keyboard.press("r");
      await waitForDiagnosticsFieldAndSettle(page, {
        fieldSelector: ".diagnostics-center",
        predicate: "equals",
        expectedValue: initialDiagnostics.center,
      });
      const resetSnapshot = await readDiagnosticsSnapshot(page);
      assert.equal(resetSnapshot.scale, initialDiagnostics.scale);

      await page.keyboard.press("p");
      await page.locator("#presets-panel:not(.hidden)").waitFor();
      await page.locator("#diagnostics-panel").waitFor({ state: "hidden" });
      await page.keyboard.press("p");
      await page.locator("#presets-panel").waitFor({ state: "hidden" });

      await page.keyboard.press("?");
      await page.locator("#shortcuts-dialog[open]").waitFor();
      await page.keyboard.press("Escape");
      await page.waitForFunction(() => {
        const dialog = document.querySelector<HTMLDialogElement>("#shortcuts-dialog");
        return Boolean(dialog && !dialog.open);
      });

      await telemetry.assertZeroIssues("interactive navigation and shortcuts");
    } finally {
      await Promise.allSettled([context?.close(), fractalServer?.stop()]);
    }
  });

  void it("switches Mandelbrot to Julia and back with visible compositor pixel updates", async () => {
    assert.ok(browser);
    let fractalServer: RunningFractalServer | undefined = undefined;
    let context: BrowserContext | undefined = undefined;
    try {
      fractalServer = await startFractalServer();
      context = await browser.newContext({ viewport: DESKTOP_VIEWPORT });
      const page = await context.newPage();
      const telemetry = await attachPageTelemetry(page);

      await page.goto(fractalServer.launchUrl, { waitUntil: "domcontentloaded" });
      await waitForExplorerBootAndSettle(page);
      const mandelbrotSample = await captureViewportSample(page);
      assertNonBlankFractalSample(mandelbrotSample, "Mandelbrot before switch");

      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel:not(.hidden)").waitFor();
      const mandelbrotCenter =
        (await page.locator(".diagnostics-center").textContent())?.trim() ?? "";

      await page.locator("#settings-button").click();
      await page.locator("#settings-pane:not(.hidden)").waitFor();
      assert.equal(
        await page
          .locator("#fractal-parameters")
          .evaluate(element => element.classList.contains("hidden")),
        true,
      );
      await page.locator("#fractal-settings select").selectOption(FRACTAL_JULIA);
      await page.locator("#fractal-parameters:not(.hidden)").waitFor();
      await waitForAllImagesInContainerLoaded(page, "#fractal-parameters", 1);

      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel:not(.hidden)").waitFor();
      await waitForDiagnosticsFieldAndSettle(page, {
        fieldSelector: ".diagnostics-center",
        predicate: "changed",
        expectedValue: mandelbrotCenter,
      });
      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel").waitFor({ state: "hidden" });

      const juliaSample = await captureViewportSample(page);
      assertNonBlankFractalSample(juliaSample, "Julia after switch");
      assert.ok(
        computeChangedSampleRatio(mandelbrotSample, juliaSample) > 0.25,
        "Expected switching Mandelbrot to Julia to significantly change viewport pixels",
      );

      await page.locator("#settings-button").click();
      await page.locator("#settings-pane:not(.hidden)").waitFor();
      await page.locator("#fractal-settings select").selectOption(FRACTAL_MANDELBROT);
      await page.locator("#fractal-parameters").waitFor({ state: "hidden" });
      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel:not(.hidden)").waitFor();
      await waitForDiagnosticsFieldAndSettle(page, {
        fieldSelector: ".diagnostics-center",
        predicate: "equals",
        expectedValue: mandelbrotCenter,
      });
      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel").waitFor({ state: "hidden" });

      const restoredSample = await captureViewportSample(page);
      assert.ok(
        computeChangedSampleRatio(juliaSample, restoredSample) > 0.25,
        "Expected switching Julia back to Mandelbrot to significantly change viewport pixels",
      );
      assert.ok(
        computeChangedSampleRatio(mandelbrotSample, restoredSample) < 0.05,
        "Expected restored Mandelbrot pixels to match initial Mandelbrot render",
      );

      await telemetry.assertZeroIssues("Mandelbrot <-> Julia switch");
    } finally {
      await Promise.allSettled([context?.close(), fractalServer?.stop()]);
    }
  });

  void it("preempts an older tab with CloseFrame(4000) and reconnects cleanly on button click", async () => {
    assert.ok(browser);
    let fractalServer: RunningFractalServer | undefined = undefined;
    let context: BrowserContext | undefined = undefined;
    try {
      fractalServer = await startFractalServer();
      context = await browser.newContext({ viewport: DESKTOP_VIEWPORT });
      const firstTab = await context.newPage();
      const firstTelemetry = await attachPageTelemetry(firstTab);
      await firstTab.goto(fractalServer.launchUrl, { waitUntil: "domcontentloaded" });
      await waitForExplorerBootAndSettle(firstTab);
      const mandelbrotSample = await captureViewportSample(firstTab);
      await firstTab.locator("#diagnostics-button").click();
      await firstTab.locator("#diagnostics-panel:not(.hidden)").waitFor();
      const mandelbrotCenter =
        (await firstTab.locator(".diagnostics-center").textContent())?.trim() ?? "";

      const secondTab = await context.newPage();
      const secondTelemetry = await attachPageTelemetry(secondTab);
      await secondTab.goto(`${fractalServer.origin}/`, { waitUntil: "domcontentloaded" });
      await waitForExplorerBootAndSettle(secondTab);

      const firstNoticeText = firstTab.locator(
        ".status-bar-notice:not(.hidden) .status-bar-notice-text",
      );
      await firstNoticeText.waitFor();
      assert.equal(
        (await firstNoticeText.textContent())?.trim(),
        "Paused \u2014 active in another tab",
      );
      const firstReconnectButton = firstTab.locator(".status-bar-action:not(.hidden)");
      await firstReconnectButton.waitFor();
      assert.equal((await firstReconnectButton.textContent())?.trim(), "Reconnect");

      // Mutate shared server state via secondTab before reconnecting firstTab so post-reconnect
      // verification proves fresh ServerInit and streamed binary frames rather than stale pixels.
      await secondTab.locator("#settings-button").click();
      await secondTab.locator("#settings-pane:not(.hidden)").waitFor();
      await secondTab.locator("#fractal-settings select").selectOption(FRACTAL_JULIA);
      await secondTab.locator("#diagnostics-button").click();
      await secondTab.locator("#diagnostics-panel:not(.hidden)").waitFor();
      await waitForDiagnosticsFieldAndSettle(secondTab, {
        fieldSelector: ".diagnostics-center",
        predicate: "changed",
        expectedValue: mandelbrotCenter,
      });

      await firstReconnectButton.click();
      await firstTab.locator(".status-bar-notice").waitFor({ state: "hidden" });
      await waitForDiagnosticsFieldAndSettle(firstTab, {
        fieldSelector: ".diagnostics-center",
        predicate: "changed",
        expectedValue: mandelbrotCenter,
      });
      await firstTab.locator("#diagnostics-button").click();
      await firstTab.locator("#diagnostics-panel").waitFor({ state: "hidden" });
      const reconnectedSample = await captureViewportSample(firstTab);
      assertNonBlankFractalSample(reconnectedSample, "reconnected first tab");
      assert.ok(
        computeChangedSampleRatio(mandelbrotSample, reconnectedSample) > 0.25,
        "Expected reconnected first tab to stream updated Julia frames instead of stale Mandelbrot pixels",
      );

      const secondNoticeText = secondTab.locator(
        ".status-bar-notice:not(.hidden) .status-bar-notice-text",
      );
      await secondNoticeText.waitFor();
      assert.equal(
        (await secondNoticeText.textContent())?.trim(),
        "Paused \u2014 active in another tab",
      );

      await firstTelemetry.assertZeroIssues("preempted and reconnected first tab");
      await secondTelemetry.assertZeroIssues("superseded second tab");
    } finally {
      await Promise.allSettled([context?.close(), fractalServer?.stop()]);
    }
  });
});

async function readDiagnosticsSnapshot(page: Page): Promise<{
  readonly center: string;
  readonly scale: string;
  readonly rotation: string;
  readonly resolution: string;
  readonly renderStatus: string;
  readonly completedPasses: number;
}> {
  const selectors = [
    ".diagnostics-center",
    ".diagnostics-scale",
    ".diagnostics-rotation",
    ".diagnostics-resolution",
    ".diagnostics-render-status",
  ];
  const { values, completedPasses } = await page.evaluate(
    (items: readonly string[]) => ({
      values: items.map(selector => document.querySelector(selector)?.textContent.trim() ?? ""),
      completedPasses: document.querySelectorAll(".diagnostics-pass.complete").length,
    }),
    selectors,
  );
  return {
    center: values[0] ?? "",
    scale: values[1] ?? "",
    rotation: values[2] ?? "",
    resolution: values[3] ?? "",
    renderStatus: values[4] ?? "",
    completedPasses,
  };
}
