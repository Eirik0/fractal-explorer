import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import {
  type AppStateSource,
  AppStateStore,
  bindTransportSync,
  createInitialAppState,
  reconcileServerInit,
} from "./app_state.ts";
import {
  DEFAULT_JULIA_CX,
  DEFAULT_JULIA_CY,
  DEFAULT_PANEL_BACKGROUND_COLOR,
  DEFAULT_PANEL_BLUR_PX,
  DEFAULT_PANEL_BORDER_OPACITY,
  DEFAULT_PANEL_FOREGROUND_COLOR,
  DEFAULT_PANEL_OPACITY,
  DEFAULT_PANEL_TEXT_SHADOW_OPACITY,
  MAX_PANEL_BLUR_PX,
  MAX_PANEL_BORDER_OPACITY,
  MAX_PANEL_OPACITY,
  MAX_PANEL_TEXT_SHADOW_OPACITY,
  MIN_PANEL_BLUR_PX,
  MIN_PANEL_BORDER_OPACITY,
  MIN_PANEL_OPACITY,
  MIN_PANEL_TEXT_SHADOW_OPACITY,
} from "./app_state_api.ts";
import {
  CLIENT_COLOR_SETTINGS,
  CLIENT_FRACTAL_SETTINGS,
  CLIENT_RENDER_SETTINGS,
  CLIENT_THREAD_SETTINGS,
  type ClientMessage,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_MARIANI_SILVER,
  RENDER_STRATEGY_SCANLINE,
  SERVER_INIT,
  type ServerInit,
} from "./protocol_api.ts";
import { type RenderTransport } from "./render_transport.ts";
import {
  DEFAULT_OVERLAY_FADE_MS,
  type IndicatorSettings,
  OVERLAY_COLOR_MONOCHROME,
  OVERLAY_COLOR_PASS,
  OVERLAY_COLOR_THREAD,
} from "./transport_api.ts";

function makeServerInit(overrides?: Partial<ServerInit>): ServerInit {
  return {
    type: SERVER_INIT,
    threads: { maxThreads: 8, threadCount: 4 },
    fractal: { fractal: FRACTAL_MANDELBROT },
    maxIterations: 256,
    strategy: RENDER_STRATEGY_MARIANI_SILVER,
    passMask: 0b11_1111,
    palette: [
      { r: 0, g: 0, b: 0, steps: 16 },
      { r: 255, g: 255, b: 255, steps: 32 },
    ],
    presets: [],
    ...overrides,
  };
}

void describe("AppStateStore and ServerInit reconciliation", () => {
  void it("initializes defaults from ServerInit and preserves client preferences across reconnect", () => {
    const store = new AppStateStore(createInitialAppState(makeServerInit()));
    const initial = store.getSnapshot();
    assert.deepEqual(initial.panelTheme, {
      opacity: DEFAULT_PANEL_OPACITY,
      blurPx: DEFAULT_PANEL_BLUR_PX,
      textShadowOpacity: DEFAULT_PANEL_TEXT_SHADOW_OPACITY,
      borderOpacity: DEFAULT_PANEL_BORDER_OPACITY,
      background: DEFAULT_PANEL_BACKGROUND_COLOR,
      foreground: DEFAULT_PANEL_FOREGROUND_COLOR,
    });
    assert.equal(initial.highDpi, true);
    assert.deepEqual(initial.lastJulia, { cx: DEFAULT_JULIA_CX, cy: DEFAULT_JULIA_CY });
    assert.equal(initial.selectedColorIndex, 1);

    store.setPanelTheme({
      opacity: 75,
      blurPx: 6,
      textShadowOpacity: 50,
      borderOpacity: 35,
      background: "#101010",
      foreground: "#eeeeee",
    });
    store.setHighDpi(false);
    store.setIndicators({
      highContrast: true,
      renderIndicator: true,
      cursorTrails: true,
      activeRegions: true,
      colorMode: OVERLAY_COLOR_THREAD,
      fadeDurationMs: 1200,
    });
    store.selectColorIndex(0);

    const sources: AppStateSource[] = [];
    const unsubscribe = store.subscribe((_next, _previous, source) => {
      sources.push(source);
    });

    store.applyServerInit(
      makeServerInit({
        fractal: { fractal: FRACTAL_JULIA, cx: -0.4, cy: 0.6 },
        maxIterations: 1024,
        strategy: RENDER_STRATEGY_SCANLINE,
        passMask: 0b10_0000,
        threads: { maxThreads: 16, threadCount: 12 },
        palette: [{ r: 10, g: 20, b: 30, steps: 8 }],
      }),
    );

    assert.deepEqual(sources, ["server"]);
    const afterReconnect = store.getSnapshot();
    assert.deepEqual(afterReconnect.panelTheme, {
      opacity: 75,
      blurPx: 6,
      textShadowOpacity: 50,
      borderOpacity: 35,
      background: "#101010",
      foreground: "#eeeeee",
    });
    assert.equal(afterReconnect.highDpi, false);
    assert.deepEqual(afterReconnect.indicators, {
      highContrast: true,
      renderIndicator: true,
      cursorTrails: true,
      activeRegions: true,
      splitIndicator: false,
      completionIndicator: false,
      colorMode: OVERLAY_COLOR_THREAD,
      fadeDurationMs: 1200,
    });
    assert.deepEqual(afterReconnect.fractal, { fractal: FRACTAL_JULIA, cx: -0.4, cy: 0.6 });
    assert.deepEqual(afterReconnect.lastJulia, { cx: -0.4, cy: 0.6 });
    assert.equal(afterReconnect.maxIterations, 1024);
    assert.equal(afterReconnect.strategy, RENDER_STRATEGY_SCANLINE);
    assert.deepEqual(afterReconnect.threads, { maxThreads: 16, threadCount: 12 });
    assert.equal(afterReconnect.selectedColorIndex, 0);

    unsubscribe();
    store.setHighDpi(true);
    assert.deepEqual(sources, ["server"]);
  });

  void it("preserves Julia parameters across Mandelbrot switches and deduplicates no-op edits", () => {
    const store = new AppStateStore(createInitialAppState(makeServerInit()));

    let count = 0;
    store.subscribe(() => {
      count += 1;
    });

    store.setHighDpi(true);
    store.setThreadCount(4);
    store.setRenderSettings({ maxIterations: 256 });
    store.setPanelTheme({ opacity: DEFAULT_PANEL_OPACITY });
    store.setIndicators({ renderIndicator: false });
    assert.equal(count, 0);

    store.setFractalKind(FRACTAL_JULIA);
    store.setJuliaParams(0.285, 0.01);
    store.setFractalKind(FRACTAL_MANDELBROT);
    store.setFractalKind(FRACTAL_JULIA);
    assert.deepEqual(store.getSnapshot().fractal, { fractal: FRACTAL_JULIA, cx: 0.285, cy: 0.01 });

    // AppStateStore.setFractal applies full FractalDescriptor payloads, updates lastJulia on Julia
    // descriptors, preserves lastJulia on Mandelbrot switches, and deduplicates no-op re-applies.
    const countBeforeSetFractal = count;
    store.setFractal({ fractal: FRACTAL_JULIA, cx: 0.285, cy: 0.01 });
    assert.equal(count, countBeforeSetFractal);

    store.setFractal({ fractal: FRACTAL_JULIA, cx: -0.123, cy: 0.745 });
    assert.equal(count, countBeforeSetFractal + 1);
    assert.deepEqual(store.getSnapshot().fractal, {
      fractal: FRACTAL_JULIA,
      cx: -0.123,
      cy: 0.745,
    });
    assert.deepEqual(store.getSnapshot().lastJulia, { cx: -0.123, cy: 0.745 });

    store.setFractal({ fractal: FRACTAL_MANDELBROT });
    assert.equal(count, countBeforeSetFractal + 2);
    assert.deepEqual(store.getSnapshot().fractal, { fractal: FRACTAL_MANDELBROT });
    assert.deepEqual(store.getSnapshot().lastJulia, { cx: -0.123, cy: 0.745 });

    store.setFractal({ fractal: FRACTAL_MANDELBROT });
    assert.equal(count, countBeforeSetFractal + 2);

    store.setPalette([], undefined);
    assert.equal(store.getSnapshot().selectedColorIndex, undefined);
  });

  void it("enforces integer range contracts for all PanelTheme sliders in setPanelTheme and deduplicates no-ops", () => {
    const store = new AppStateStore(createInitialAppState(makeServerInit()));
    assert.equal(DEFAULT_PANEL_OPACITY, 50);
    assert.equal(MIN_PANEL_OPACITY, 0);
    assert.equal(MAX_PANEL_OPACITY, 100);
    assert.equal(DEFAULT_PANEL_BLUR_PX, 4);
    assert.equal(MIN_PANEL_BLUR_PX, 0);
    assert.equal(MAX_PANEL_BLUR_PX, 16);
    assert.equal(DEFAULT_PANEL_TEXT_SHADOW_OPACITY, 80);
    assert.equal(MIN_PANEL_TEXT_SHADOW_OPACITY, 0);
    assert.equal(MAX_PANEL_TEXT_SHADOW_OPACITY, 100);
    assert.equal(DEFAULT_PANEL_BORDER_OPACITY, 20);
    assert.equal(MIN_PANEL_BORDER_OPACITY, 0);
    assert.equal(MAX_PANEL_BORDER_OPACITY, 100);

    let commits = 0;
    store.subscribe(() => {
      commits += 1;
    });

    store.setPanelTheme({
      opacity: MIN_PANEL_OPACITY,
      blurPx: MAX_PANEL_BLUR_PX,
      textShadowOpacity: MIN_PANEL_TEXT_SHADOW_OPACITY,
      borderOpacity: MAX_PANEL_BORDER_OPACITY,
    });
    assert.equal(store.getSnapshot().panelTheme.opacity, MIN_PANEL_OPACITY);
    assert.equal(store.getSnapshot().panelTheme.blurPx, MAX_PANEL_BLUR_PX);
    assert.equal(store.getSnapshot().panelTheme.textShadowOpacity, MIN_PANEL_TEXT_SHADOW_OPACITY);
    assert.equal(store.getSnapshot().panelTheme.borderOpacity, MAX_PANEL_BORDER_OPACITY);
    assert.equal(commits, 1);

    // Repeating current values is a no-op.
    store.setPanelTheme({
      opacity: MIN_PANEL_OPACITY,
      blurPx: MAX_PANEL_BLUR_PX,
      textShadowOpacity: MIN_PANEL_TEXT_SHADOW_OPACITY,
      borderOpacity: MAX_PANEL_BORDER_OPACITY,
    });
    assert.equal(commits, 1);

    store.setPanelTheme({ opacity: MAX_PANEL_OPACITY, blurPx: MIN_PANEL_BLUR_PX });
    assert.equal(store.getSnapshot().panelTheme.opacity, MAX_PANEL_OPACITY);
    assert.equal(store.getSnapshot().panelTheme.blurPx, MIN_PANEL_BLUR_PX);
    assert.equal(commits, 2);

    for (const invalid of [MIN_PANEL_OPACITY - 1, MAX_PANEL_OPACITY + 1, 74.5, Number.NaN]) {
      assert.throws(() => {
        store.setPanelTheme({ opacity: invalid });
      }, /Panel opacity out of bounds/u);
    }
    for (const invalid of [MIN_PANEL_BLUR_PX - 1, MAX_PANEL_BLUR_PX + 1, 2.5, Number.NaN]) {
      assert.throws(() => {
        store.setPanelTheme({ blurPx: invalid });
      }, /Panel blur out of bounds/u);
    }
    for (const invalid of [
      MIN_PANEL_TEXT_SHADOW_OPACITY - 1,
      MAX_PANEL_TEXT_SHADOW_OPACITY + 1,
      10.5,
    ]) {
      assert.throws(() => {
        store.setPanelTheme({ textShadowOpacity: invalid });
      }, /Panel text shadow out of bounds/u);
    }
    for (const invalid of [MIN_PANEL_BORDER_OPACITY - 1, MAX_PANEL_BORDER_OPACITY + 1, 10.5]) {
      assert.throws(() => {
        store.setPanelTheme({ borderOpacity: invalid });
      }, /Panel border opacity out of bounds/u);
    }
    assert.equal(commits, 2);
  });

  void it("dispatches only changed RenderTransport payloads on local commits and suppresses server echoes", () => {
    const store = new AppStateStore(createInitialAppState(makeServerInit()));
    const clientMessages: ClientMessage[] = [];
    const indicatorMessages: IndicatorSettings[] = [];
    const transport: RenderTransport = {
      sendClientMessage: message => {
        clientMessages.push(message);
      },
      sendOverlayResize: () => {},
      sendIndicatorSettings: indicators => {
        indicatorMessages.push(indicators);
      },
    };
    const unbind = bindTransportSync(store, transport);

    store.setPanelTheme({ opacity: 60 });
    store.setHighDpi(false);
    store.selectColorIndex(0);
    store.applyServerInit(makeServerInit({ maxIterations: 512 }));
    assert.equal(clientMessages.length, 0);
    assert.equal(indicatorMessages.length, 0);

    store.setFractalKind(FRACTAL_JULIA);
    store.setRenderSettings({ strategy: RENDER_STRATEGY_SCANLINE });
    store.setThreadCount(6);
    store.setPalette([{ r: 1, g: 2, b: 3, steps: 10 }], 0);
    store.setIndicators({ splitIndicator: true });

    assert.deepEqual(clientMessages, [
      {
        type: CLIENT_FRACTAL_SETTINGS,
        fractal: { fractal: FRACTAL_JULIA, cx: DEFAULT_JULIA_CX, cy: DEFAULT_JULIA_CY },
      },
      {
        type: CLIENT_RENDER_SETTINGS,
        maxIterations: 512,
        strategy: RENDER_STRATEGY_SCANLINE,
        passMask: 0b11_1111,
      },
      {
        type: CLIENT_THREAD_SETTINGS,
        threadCount: 6,
      },
      {
        type: CLIENT_COLOR_SETTINGS,
        palette: [{ r: 1, g: 2, b: 3, steps: 10 }],
      },
    ]);
    assert.deepEqual(indicatorMessages, [
      {
        highContrast: false,
        renderIndicator: false,
        cursorTrails: false,
        activeRegions: false,
        splitIndicator: true,
        completionIndicator: false,
        colorMode: OVERLAY_COLOR_THREAD,
        fadeDurationMs: DEFAULT_OVERLAY_FADE_MS,
      },
    ]);

    unbind();
    store.setThreadCount(2);
    assert.equal(clientMessages.length, 4);
  });

  void it("preserves custom and explicit 0 ms fade durations across applyReducedMotion transitions", () => {
    const store = new AppStateStore(createInitialAppState(makeServerInit()));

    // Booting with reduced motion ON clamps default 550 ms -> 0 and restores 550 ms when turned OFF.
    store.applyReducedMotion(true);
    assert.equal(store.getSnapshot().indicators.fadeDurationMs, 0);
    store.applyReducedMotion(false);
    assert.equal(store.getSnapshot().indicators.fadeDurationMs, DEFAULT_OVERLAY_FADE_MS);

    // Custom user fadeDurationMs (1200 ms) round-trips across reduced-motion ON -> OFF.
    store.setIndicators({ fadeDurationMs: 1_200 });
    store.applyReducedMotion(true);
    assert.equal(store.getSnapshot().indicators.fadeDurationMs, 0);
    store.applyReducedMotion(false);
    assert.equal(store.getSnapshot().indicators.fadeDurationMs, 1_200);

    // Explicit manual 0 ms is preserved across reduced-motion ON -> OFF.
    store.setIndicators({ fadeDurationMs: 0 });
    store.applyReducedMotion(true);
    store.applyReducedMotion(false);
    assert.equal(store.getSnapshot().indicators.fadeDurationMs, 0);

    // Manual non-zero override followed by manual return to 0 ms while reduced motion is ON
    // clears the restore slot so turning reduced motion OFF preserves the user's explicit 0 ms.
    store.setIndicators({ fadeDurationMs: 800 });
    store.applyReducedMotion(true);
    assert.equal(store.getSnapshot().indicators.fadeDurationMs, 0);
    store.setIndicators({ fadeDurationMs: 1_000 });
    store.setIndicators({ fadeDurationMs: 0 });
    store.applyReducedMotion(false);
    assert.equal(store.getSnapshot().indicators.fadeDurationMs, 0);

    // Explicit no-op setIndicators({ fadeDurationMs: 0 }) while reduced motion is active also
    // supersedes reduced-motion provenance.
    store.setIndicators({ fadeDurationMs: 700 });
    store.applyReducedMotion(true);
    store.setIndicators({ fadeDurationMs: 0 });
    store.applyReducedMotion(false);
    assert.equal(store.getSnapshot().indicators.fadeDurationMs, 0);
  });

  void it("reconcileServerInit always produces an in-bounds selectedColorIndex and preserves client fields", () => {
    fc.assert(
      fc.property(
        fc.record({
          opacity: fc.integer({ min: MIN_PANEL_OPACITY, max: MAX_PANEL_OPACITY }),
          highDpi: fc.boolean(),
          highContrast: fc.boolean(),
          renderIndicator: fc.boolean(),
          cursorTrails: fc.boolean(),
          activeRegions: fc.boolean(),
          splitIndicator: fc.boolean(),
          completionIndicator: fc.boolean(),
          colorMode: fc.constantFrom(
            OVERLAY_COLOR_MONOCHROME,
            OVERLAY_COLOR_THREAD,
            OVERLAY_COLOR_PASS,
          ),
          fadeDurationMs: fc.integer({ min: 0, max: 4000 }),
          paletteLen: fc.integer({ min: 0, max: 8 }),
          selectedIndex: fc.option(fc.integer({ min: -5, max: 12 }), { nil: undefined }),
        }),
        input => {
          const base = createInitialAppState(makeServerInit());
          const customized = {
            ...base,
            panelTheme: { ...base.panelTheme, opacity: input.opacity },
            highDpi: input.highDpi,
            indicators: {
              highContrast: input.highContrast,
              renderIndicator: input.renderIndicator,
              cursorTrails: input.cursorTrails,
              activeRegions: input.activeRegions,
              splitIndicator: input.splitIndicator,
              completionIndicator: input.completionIndicator,
              colorMode: input.colorMode,
              fadeDurationMs: input.fadeDurationMs,
            },
            selectedColorIndex: input.selectedIndex,
          };
          const palette = Array.from({ length: input.paletteLen }, (_, i) => ({
            r: i,
            g: i,
            b: i,
            steps: 8,
          }));
          const next = reconcileServerInit(customized, makeServerInit({ palette }));
          assert.equal(next.panelTheme.opacity, input.opacity);
          assert.equal(next.highDpi, input.highDpi);
          assert.deepEqual(next.indicators, customized.indicators);
          if (input.paletteLen === 0) {
            assert.equal(next.selectedColorIndex, undefined);
          } else {
            assert.ok(next.selectedColorIndex !== undefined);
            assert.ok(next.selectedColorIndex >= 0 && next.selectedColorIndex < input.paletteLen);
          }
        },
      ),
      { numRuns: 64 },
    );
  });
});
