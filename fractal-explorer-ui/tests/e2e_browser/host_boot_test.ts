import assert from "node:assert/strict";
import { after, before, describe, it } from "node:test";

import { type Browser } from "playwright-core";

import { FRACTAL_JULIA } from "../../src/core_protocol/protocol_api.ts";
import {
  blockServiceWorkerRegistration,
  launchHeadlessBrowser,
} from "./testing/browser_launcher.ts";
import { assertNonBlankFractalSample, captureViewportSample } from "./testing/canvas_oracle.ts";
import {
  type RunningFractalServer,
  type RunningStaticWebServer,
  startFractalServer,
  startStaticWebServer,
} from "./testing/host_fixtures.ts";
import { attachPageTelemetry } from "./testing/page_telemetry.ts";
import {
  waitForAllImagesInContainerLoaded,
  waitForCrossOriginIsolationReady,
  waitForExplorerBootAndSettle,
} from "./testing/wait_conditions.ts";

const DESKTOP_VIEWPORT = { width: 1280, height: 720 };
// Keep single-threaded Wasm strictly above the 640px mobile breakpoint while bounding 64x pixel
// work so full default settle + auto-hide stays fast and deterministic on 4-vCPU CI runners.
const SINGLE_THREADED_DESKTOP_VIEWPORT = { width: 680, height: 380 };
const SINGLE_THREADED_SETTLE_TIMEOUT_MS = 30_000;
const EXPECTED_PRESET_THUMBNAIL_COUNT = 24;

void describe("Headless browser E2E host boot and asset parity", () => {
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

  void it("boots fractal_server with strict CSP, renders OffscreenCanvas over WebSocket, settles, and loads all PNG assets", async () => {
    assert.ok(browser && fractalServer);
    const context = await browser.newContext({ viewport: DESKTOP_VIEWPORT });
    try {
      const page = await context.newPage();
      const telemetry = await attachPageTelemetry(page);

      const response = await page.goto(fractalServer.launchUrl, { waitUntil: "domcontentloaded" });
      assert.ok(response, "Expected initial HTTP response from fractal_server");
      const cspHeader = response.headers()["content-security-policy"] ?? "";
      assert.match(cspHeader, /default-src 'self'/u);
      assert.match(cspHeader, /worker-src 'self'/u);

      await waitForExplorerBootAndSettle(page);
      assert.equal(await page.evaluate(() => globalThis.crossOriginIsolated), true);

      const frameSample = await captureViewportSample(page);
      assertNonBlankFractalSample(frameSample, "fractal_server initial boot");

      await page.locator("#presets-button").click();
      await page.locator("#presets-panel:not(.hidden)").waitFor();
      const loadedThumbnails = await waitForAllImagesInContainerLoaded(
        page,
        "#presets-panel .preset-grid",
        EXPECTED_PRESET_THUMBNAIL_COUNT,
      );
      assert.equal(loadedThumbnails, EXPECTED_PRESET_THUMBNAIL_COUNT);
      await page.locator("#presets-button").click();

      await page.locator("#settings-button").click();
      await page.locator("#settings-pane:not(.hidden)").waitFor();
      await page.locator("#fractal-settings select").selectOption(FRACTAL_JULIA);
      await page.locator("#fractal-parameters:not(.hidden)").waitFor();
      const loadedMaps = await waitForAllImagesInContainerLoaded(page, "#fractal-parameters", 1);
      assert.equal(loadedMaps, 1);

      await telemetry.assertZeroIssues("fractal_server boot");
    } finally {
      await context.close();
    }
  });

  void it("boots static web bundle with COI service worker COOP/COEP SharedArrayBuffer threaded Wasm", async () => {
    assert.ok(browser && staticWebServer);
    const context = await browser.newContext({
      viewport: DESKTOP_VIEWPORT,
      serviceWorkers: "allow",
    });
    try {
      const page = await context.newPage();
      const telemetry = await attachPageTelemetry(page);

      await page.goto(staticWebServer.url, { waitUntil: "domcontentloaded" });
      await waitForCrossOriginIsolationReady(page);
      await waitForExplorerBootAndSettle(page);

      const noticeHidden = await page
        .locator(".status-bar-notice")
        .evaluate(element => element.classList.contains("hidden"));
      assert.equal(noticeHidden, true, "Threaded COI Wasm boot must not show fallback warning");

      const frameSample = await captureViewportSample(page);
      assertNonBlankFractalSample(frameSample, "static web threaded Wasm boot");

      await page.locator("#presets-button").click();
      await page.locator("#presets-panel:not(.hidden)").waitFor();
      const loadedThumbnails = await waitForAllImagesInContainerLoaded(
        page,
        "#presets-panel .preset-grid",
        EXPECTED_PRESET_THUMBNAIL_COUNT,
      );
      assert.equal(loadedThumbnails, EXPECTED_PRESET_THUMBNAIL_COUNT);

      await telemetry.assertZeroIssues("static web threaded Wasm boot");
    } finally {
      await context.close();
    }
  });

  void it("falls back cleanly to single-threaded Wasm when Service Workers are blocked", async () => {
    assert.ok(browser && staticWebServer);
    const context = await browser.newContext({
      viewport: SINGLE_THREADED_DESKTOP_VIEWPORT,
    });
    try {
      const page = await context.newPage();
      await blockServiceWorkerRegistration(page);
      const telemetry = await attachPageTelemetry(page);

      await page.goto(staticWebServer.url, { waitUntil: "domcontentloaded" });
      await waitForExplorerBootAndSettle(page, SINGLE_THREADED_SETTLE_TIMEOUT_MS);

      assert.equal(await page.evaluate(() => globalThis.crossOriginIsolated), false);
      const noticeLocator = page.locator(".status-bar-notice:not(.hidden) .status-bar-notice-text");
      await noticeLocator.waitFor();
      const noticeText = await noticeLocator.textContent();
      assert.match(noticeText ?? "", /Single-threaded mode:/u);

      const frameSample = await captureViewportSample(page);
      assertNonBlankFractalSample(frameSample, "static web single-threaded fallback");

      await telemetry.assertZeroIssues("static web single-threaded fallback");
    } finally {
      await context.close();
    }
  });
});
