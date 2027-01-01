import assert from "node:assert/strict";
import { after, before, describe, it } from "node:test";

import { type Browser, type BrowserContext, type Page } from "playwright-core";

import { launchHeadlessBrowser } from "./testing/browser_launcher.ts";
import {
  analyzeShiftedStageScreenshots,
  analyzeStageCoverage,
  assertNonBlankFractalSample,
  captureStagePng,
  captureViewportSample,
} from "./testing/canvas_oracle.ts";
import {
  type RunningFractalServer,
  type RunningStaticWebServer,
  startFractalServer,
  startStaticWebServer,
} from "./testing/host_fixtures.ts";
import { attachPageTelemetry } from "./testing/page_telemetry.ts";
import {
  DEFAULT_WAIT_TIMEOUT_MS,
  waitForCrossOriginIsolationReady,
  waitForExplorerBootAndSettle,
} from "./testing/wait_conditions.ts";

const DESKTOP_VIEWPORT = { width: 1280, height: 720 };
// `#diagnostics-panel` is a 310 px floating panel anchored on the left (`left: 10px`).
const DIAGNOSTICS_LEFT_CLEARANCE_PX = 340;
// Pan left (`-200 px`) so the newly exposed border strip lies on the right edge, completely clear
// of the left-anchored `#diagnostics-panel`.
const DRAG_START_X = 760;
const DRAG_START_Y = 320;
const DRAG_SHIFT_X = -200;
const DRAG_SHIFT_Y = 60;
// Default Mandelbrot view on 1280x720: center (-0.6, 0), span 3.1 -> scaleInv = 3.1 / 960.
const DEFAULT_MANDELBROT_SCALE_INV =
  3.1 / Math.sqrt(DESKTOP_VIEWPORT.width * DESKTOP_VIEWPORT.height);
const EXPECTED_DRAG_CENTER_RE = -0.6 - DRAG_SHIFT_X * DEFAULT_MANDELBROT_SCALE_INV;
const EXPECTED_DRAG_CENTER_IM = DRAG_SHIFT_Y * DEFAULT_MANDELBROT_SCALE_INV;
const CENTER_MATCH_TOLERANCE = 0.01;
// Northern Seahorse Valley exterior ridge (-0.75 + 0.30i on default (-0.6, 0, span 3.1)): rich
// multi-band color detail across rapid zoom-in and zoom-out without landing in the 100k-iteration
// spiral cusp that can exceed the 20s 64x-AA settle budget under 4-vCPU CI contention.
const RAPID_ZOOM_ANCHOR_X = 594;
const RAPID_ZOOM_ANCHOR_Y = 268;
const RAPID_ZOOM_IN_DELTA_Y = -120;
const RAPID_ZOOM_IN_TICKS = 36;
const SINGLE_ZOOM_OUT_DELTA_Y = 480;
// Ctrl+Drag around center (640, 360) from (780, 360) to (760, 440): atan2(80, 120) ~= 33.7 deg.
const EXPECTED_ROTATION_DEG = (Math.atan2(80, 120) * 180) / Math.PI;
const ROTATION_MATCH_TOLERANCE_DEG = 1.5;

void describe("Headless browser E2E live matte reprojection, pan preservation, and rapid zoom", () => {
  let browser: Browser | undefined = undefined;

  before(async () => {
    browser = await launchHeadlessBrowser();
  });

  after(async () => {
    await browser?.close();
  });

  void it("preserves settled overlap pixels mid-drag and fills exposed borders once pass 0 lands", async () => {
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
      await setMagentaCanvasBackdrop(page);
      await openDiagnosticsPanel(page);
      const baselinePng = await captureStagePng(page);

      // Continuous multi-step pan drag across the viewport: immediate live display shifts the
      // preserved overlap with zero erosion or transparent holes (exposing clean backdrop on
      // unrendered strips until pass 0 completes), and backend HoldUntilComplete pass 0 fills the
      // newly revealed border strips cleanly while still holding the pointer down.
      await page.mouse.move(DRAG_START_X, DRAG_START_Y);
      await page.mouse.down();
      await page.mouse.move(DRAG_START_X + DRAG_SHIFT_X, DRAG_START_Y + DRAG_SHIFT_Y, {
        steps: 10,
      });
      await waitForTwoAnimationFrames(page);
      const immediateMidDragShift = await analyzeShiftedStageScreenshots(
        page,
        baselinePng,
        await captureStagePng(page),
        {
          shiftX: DRAG_SHIFT_X,
          shiftY: DRAG_SHIFT_Y,
          leftMarginClearancePx: DIAGNOSTICS_LEFT_CLEARANCE_PX,
        },
      );
      assert.ok(immediateMidDragShift.comparedPixels > 20_000);
      assert.equal(
        immediateMidDragShift.overlapMagentaPixels,
        0,
        `Expected 0 magenta holes in preserved pan overlap mid-drag, got ${immediateMidDragShift.overlapMagentaPixels.toString()}`,
      );
      assert.ok(
        immediateMidDragShift.shiftedMatchRatio >= 0.98,
        `Expected immediate mid-drag pan overlap to preserve settled pixels (>= 0.98 match), got ${immediateMidDragShift.shiftedMatchRatio.toFixed(4)}`,
      );

      await waitForDiagnosticsCenterNear(
        page,
        EXPECTED_DRAG_CENTER_RE,
        EXPECTED_DRAG_CENTER_IM,
        CENTER_MATCH_TOLERANCE,
      );
      await waitForTwoAnimationFrames(page);

      const midDragPng = await captureStagePng(page);
      const midDragCoverage = await analyzeStageCoverage(
        page,
        midDragPng,
        DIAGNOSTICS_LEFT_CLEARANCE_PX,
      );
      assert.ok(midDragCoverage.sampledPixels > 50_000);
      assert.equal(
        midDragCoverage.magentaPixels,
        0,
        `Expected 0 unrendered magenta border chunks once pass-0 lands mid-drag, got ${midDragCoverage.magentaPixels.toString()}`,
      );

      await page.mouse.up();
      await waitForExplorerBootAndSettle(page);

      const settledPng = await captureStagePng(page);
      const settledCoverage = await analyzeStageCoverage(
        page,
        settledPng,
        DIAGNOSTICS_LEFT_CLEARANCE_PX,
      );
      assert.equal(settledCoverage.magentaPixels, 0);
      const shifted = await analyzeShiftedStageScreenshots(page, baselinePng, settledPng, {
        shiftX: DRAG_SHIFT_X,
        shiftY: DRAG_SHIFT_Y,
        leftMarginClearancePx: DIAGNOSTICS_LEFT_CLEARANCE_PX,
      });
      assert.ok(shifted.comparedPixels > 20_000);
      assert.equal(shifted.overlapMagentaPixels, 0);
      assert.ok(
        shifted.shiftedMatchRatio >= 0.98,
        `Expected settled pan overlap to preserve prior pixels (>= 0.98 match), got ${shifted.shiftedMatchRatio.toFixed(4)}`,
      );
      assert.ok(
        shifted.stationaryChangedRatio > 0.2,
        "Expected viewport pixels to move visibly after pan drag",
      );

      await telemetry.assertZeroIssues("continuous multi-step pan preservation");
    } finally {
      await Promise.allSettled([context?.close(), fractalServer?.stop()]);
    }
  });

  void it("survives rapid wheel-zoom bursts with zero black drop-outs and fills zoom-out cleanly on pass 0", async () => {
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
      await setMagentaCanvasBackdrop(page);
      await openDiagnosticsPanel(page);
      const initialScale = await readDiagnosticsText(page, ".diagnostics-scale");

      // Rapid wheel zoom-in burst aimed into the northern Seahorse Valley exterior ridge.
      // Covered zoom-in always fills 100% of the viewport with zero backdrop exposure.
      await page.mouse.move(RAPID_ZOOM_ANCHOR_X, RAPID_ZOOM_ANCHOR_Y);
      await sendWheelTicks(page, RAPID_ZOOM_IN_DELTA_Y, RAPID_ZOOM_IN_TICKS);
      await waitForTwoAnimationFrames(page);

      const midZoomPng = await captureStagePng(page);
      const midZoomCoverage = await analyzeStageCoverage(
        page,
        midZoomPng,
        DIAGNOSTICS_LEFT_CLEARANCE_PX,
      );
      assert.equal(
        midZoomCoverage.magentaPixels,
        0,
        `Rapid wheel zoom burst dropped canvas to transparent/black (${midZoomCoverage.magentaPixels.toString()} magenta px)`,
      );
      assert.ok(
        midZoomCoverage.nonBlackPixels > Math.floor(midZoomCoverage.sampledPixels * 0.1),
        "Expected rapid wheel zoom mid-burst frame to remain visible rather than solid black",
      );

      // Must settle cleanly with updated Scale and non-blank fractal output.
      await waitForDiagnosticsTextChanged(page, ".diagnostics-scale", initialScale);
      await waitForExplorerBootAndSettle(page);
      const zoomedScale = await readDiagnosticsText(page, ".diagnostics-scale");
      assert.notEqual(zoomedScale, initialScale);
      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel").waitFor({ state: "hidden" });
      const zoomedSample = await captureViewportSample(page);
      assertNonBlankFractalSample(zoomedSample, "post rapid zoom-in");

      // Single atomic zoom-out wheel event so waitForDiagnosticsTextChanged resolves strictly once
      // that zoom-out's HoldUntilComplete pass 0 lands (zero multi-tick race).
      await openDiagnosticsPanel(page);
      await page.mouse.move(RAPID_ZOOM_ANCHOR_X, RAPID_ZOOM_ANCHOR_Y);
      await page.mouse.wheel(0, SINGLE_ZOOM_OUT_DELTA_Y);
      await waitForDiagnosticsTextChanged(page, ".diagnostics-scale", zoomedScale);
      await waitForTwoAnimationFrames(page);
      const postPass0ZoomOutCoverage = await analyzeStageCoverage(
        page,
        await captureStagePng(page),
        DIAGNOSTICS_LEFT_CLEARANCE_PX,
      );
      assert.equal(
        postPass0ZoomOutCoverage.magentaPixels,
        0,
        `Post-pass-0 wheel zoom-out left unrendered border (${postPass0ZoomOutCoverage.magentaPixels.toString()} magenta px)`,
      );
      await waitForExplorerBootAndSettle(page);
      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel").waitFor({ state: "hidden" });
      const recoveredSample = await captureViewportSample(page);
      assertNonBlankFractalSample(recoveredSample, "post rapid zoom-out recovery");

      await telemetry.assertZeroIssues("rapid wheel zoom burst and recovery");
    } finally {
      await Promise.allSettled([context?.close(), fractalServer?.stop()]);
    }
  });

  void it("preserves threaded Wasm pan overlap and fills post-pass-0 pan and Ctrl+Drag rotation cleanly", async () => {
    assert.ok(browser);
    let staticWebServer: RunningStaticWebServer | undefined = undefined;
    let context: BrowserContext | undefined = undefined;
    try {
      staticWebServer = await startStaticWebServer();
      context = await browser.newContext({
        viewport: DESKTOP_VIEWPORT,
        serviceWorkers: "allow",
      });
      const page = await context.newPage();
      const telemetry = await attachPageTelemetry(page);

      await page.goto(staticWebServer.url, { waitUntil: "domcontentloaded" });
      await waitForCrossOriginIsolationReady(page);
      await waitForExplorerBootAndSettle(page);
      await setMagentaCanvasBackdrop(page);
      await openDiagnosticsPanel(page);
      const baselinePng = await captureStagePng(page);

      // Multi-step pan drag in threaded Wasm: immediate overlap pixels stay preserved with zero
      // holes, pass 0 fills exposed margins mid-drag, and settled overlap preserves prior pixels.
      await page.mouse.move(DRAG_START_X, DRAG_START_Y);
      await page.mouse.down();
      await page.mouse.move(DRAG_START_X + DRAG_SHIFT_X, DRAG_START_Y + DRAG_SHIFT_Y, {
        steps: 8,
      });
      await waitForTwoAnimationFrames(page);
      const immediateWasmPanShift = await analyzeShiftedStageScreenshots(
        page,
        baselinePng,
        await captureStagePng(page),
        {
          shiftX: DRAG_SHIFT_X,
          shiftY: DRAG_SHIFT_Y,
          leftMarginClearancePx: DIAGNOSTICS_LEFT_CLEARANCE_PX,
        },
      );
      assert.ok(immediateWasmPanShift.comparedPixels > 20_000);
      assert.equal(immediateWasmPanShift.overlapMagentaPixels, 0);
      assert.ok(
        immediateWasmPanShift.shiftedMatchRatio >= 0.98,
        `Expected threaded Wasm mid-drag pan overlap >= 0.98, got ${immediateWasmPanShift.shiftedMatchRatio.toFixed(4)}`,
      );

      await waitForDiagnosticsCenterNear(
        page,
        EXPECTED_DRAG_CENTER_RE,
        EXPECTED_DRAG_CENTER_IM,
        CENTER_MATCH_TOLERANCE,
      );
      await waitForTwoAnimationFrames(page);
      const midDragCoverage = await analyzeStageCoverage(
        page,
        await captureStagePng(page),
        DIAGNOSTICS_LEFT_CLEARANCE_PX,
      );
      assert.equal(midDragCoverage.magentaPixels, 0);

      await page.mouse.up();
      await waitForExplorerBootAndSettle(page);
      const settledPanPng = await captureStagePng(page);
      const settledPanCoverage = await analyzeStageCoverage(
        page,
        settledPanPng,
        DIAGNOSTICS_LEFT_CLEARANCE_PX,
      );
      assert.equal(settledPanCoverage.magentaPixels, 0);
      const settledPanShift = await analyzeShiftedStageScreenshots(
        page,
        baselinePng,
        settledPanPng,
        {
          shiftX: DRAG_SHIFT_X,
          shiftY: DRAG_SHIFT_Y,
          leftMarginClearancePx: DIAGNOSTICS_LEFT_CLEARANCE_PX,
        },
      );
      assert.ok(settledPanShift.comparedPixels > 20_000);
      assert.equal(settledPanShift.overlapMagentaPixels, 0);
      assert.ok(
        settledPanShift.shiftedMatchRatio >= 0.98,
        `Expected threaded Wasm pan overlap to preserve prior pixels (>= 0.98 match), got ${settledPanShift.shiftedMatchRatio.toFixed(4)}`,
      );
      assert.ok(settledPanShift.stationaryChangedRatio > 0.2);

      // Ctrl+Drag rotation around center (~33.7 deg) fills all corners cleanly once the final
      // rotated angle's pass 0 lands and settles with zero unrendered holes.
      await page.keyboard.down("Control");
      await page.mouse.move(780, 360);
      await page.mouse.down();
      await page.mouse.move(760, 440, { steps: 6 });
      await waitForDiagnosticsRotationNear(
        page,
        EXPECTED_ROTATION_DEG,
        ROTATION_MATCH_TOLERANCE_DEG,
      );
      await waitForTwoAnimationFrames(page);
      const midRotateCoverage = await analyzeStageCoverage(
        page,
        await captureStagePng(page),
        DIAGNOSTICS_LEFT_CLEARANCE_PX,
      );
      assert.equal(midRotateCoverage.magentaPixels, 0);
      await page.mouse.up();
      await page.keyboard.up("Control");
      await waitForExplorerBootAndSettle(page);

      const rotatedCoverage = await analyzeStageCoverage(
        page,
        await captureStagePng(page),
        DIAGNOSTICS_LEFT_CLEARANCE_PX,
      );
      assert.equal(rotatedCoverage.magentaPixels, 0);
      await page.locator("#diagnostics-button").click();
      await page.locator("#diagnostics-panel").waitFor({ state: "hidden" });
      assertNonBlankFractalSample(await captureViewportSample(page), "threaded Wasm post-rotate");

      await telemetry.assertZeroIssues("threaded Wasm pan and rotation");
    } finally {
      await Promise.allSettled([context?.close(), staticWebServer?.stop()]);
    }
  });
});

async function setMagentaCanvasBackdrop(page: Page): Promise<void> {
  await page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas");
    if (!canvas) {
      throw new Error("Expected #fractal-canvas element");
    }
    canvas.style.backgroundColor = "rgb(255, 0, 255)";
  });
}

async function openDiagnosticsPanel(page: Page): Promise<void> {
  await page.locator("#diagnostics-button").click();
  await page.locator("#diagnostics-panel:not(.hidden)").waitFor();
}

async function readDiagnosticsText(page: Page, selector: string): Promise<string> {
  const text = (await page.locator(selector).textContent()) ?? "";
  return text.trim();
}

async function waitForDiagnosticsCenterNear(
  page: Page,
  expectedReal: number,
  expectedImaginary: number,
  tolerance: number,
): Promise<void> {
  await page.waitForFunction(
    ({
      targetReal,
      targetImaginary,
      epsilon,
    }: {
      readonly targetReal: number;
      readonly targetImaginary: number;
      readonly epsilon: number;
    }) => {
      const text = document.querySelector(".diagnostics-center")?.textContent.trim() ?? "";
      const match = /^(-?\d+(?:\.\d+)?) ([+-]) (\d+(?:\.\d+)?)i$/u.exec(text);
      if (!match) {
        return false;
      }
      const real = Number(match[1]);
      const imaginarySign = match[2] === "-" ? -1 : 1;
      const imaginary = imaginarySign * Number(match[3]);
      return (
        Math.abs(real - targetReal) <= epsilon && Math.abs(imaginary - targetImaginary) <= epsilon
      );
    },
    { targetReal: expectedReal, targetImaginary: expectedImaginary, epsilon: tolerance },
    { timeout: DEFAULT_WAIT_TIMEOUT_MS },
  );
}

async function waitForDiagnosticsRotationNear(
  page: Page,
  expectedDegrees: number,
  toleranceDegrees: number,
): Promise<void> {
  await page.waitForFunction(
    ({ targetDegrees, epsilon }: { readonly targetDegrees: number; readonly epsilon: number }) => {
      const text = document.querySelector(".diagnostics-rotation")?.textContent.trim() ?? "";
      const match = /^(-?\d+(?:\.\d+)?)°$/u.exec(text);
      if (!match) {
        return false;
      }
      return Math.abs(Number(match[1]) - targetDegrees) <= epsilon;
    },
    { targetDegrees: expectedDegrees, epsilon: toleranceDegrees },
    { timeout: DEFAULT_WAIT_TIMEOUT_MS },
  );
}

async function waitForDiagnosticsTextChanged(
  page: Page,
  selector: string,
  previousValue: string,
): Promise<void> {
  await page.waitForFunction(
    ({
      fieldSelector,
      previous,
    }: {
      readonly fieldSelector: string;
      readonly previous: string;
    }) => {
      const field = document.querySelector(fieldSelector);
      const text = field?.textContent.trim() ?? "";
      return text.length > 0 && text !== "\u2014" && text !== previous;
    },
    { fieldSelector: selector, previous: previousValue },
    { timeout: DEFAULT_WAIT_TIMEOUT_MS },
  );
}

async function sendWheelTicks(page: Page, deltaY: number, remaining: number): Promise<void> {
  if (remaining <= 0) {
    return;
  }
  await page.mouse.wheel(0, deltaY);
  await sendWheelTicks(page, deltaY, remaining - 1);
}

async function waitForTwoAnimationFrames(page: Page): Promise<void> {
  await page.evaluate(
    () =>
      new Promise<void>(resolvePromise => {
        globalThis.requestAnimationFrame(() => {
          globalThis.requestAnimationFrame(() => {
            resolvePromise();
          });
        });
      }),
  );
}
