import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { AppStateStore, bindTransportSync, createInitialAppState } from "./app_state.ts";
import { DEFAULT_JULIA_CX, DEFAULT_JULIA_CY } from "./app_state_api.ts";
import { ExplorerCommands } from "./explorer_commands.ts";
import {
  CLIENT_FRACTAL_SETTINGS,
  CLIENT_RESET_VIEW,
  CLIENT_SET_VIEW,
  type ClientMessage,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  type PresetDescriptor,
  RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
  SERVER_INIT,
  type ServerInit,
} from "./protocol_api.ts";
import { type RenderTransport } from "./render_transport.ts";

const SAMPLE_INIT: ServerInit = {
  type: SERVER_INIT,
  threads: { maxThreads: 8, threadCount: 6 },
  fractal: { fractal: FRACTAL_MANDELBROT },
  maxIterations: 100_000,
  strategy: RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
  passMask: 63,
  palette: [{ r: 0, g: 7, b: 100, steps: 32 }],
  presets: [],
};

void describe("ExplorerCommands", () => {
  void it("resets view when switching fractal kind, skips redundant switches, and preserves camera on live Julia updates", () => {
    const messages: ClientMessage[] = [];
    const transport: RenderTransport = {
      sendClientMessage: message => {
        messages.push(message);
      },
      sendOverlayResize: () => {},
      sendIndicatorSettings: () => {},
    };
    const store = new AppStateStore(createInitialAppState(SAMPLE_INIT));
    const commands = new ExplorerCommands(store, transport);
    const unbind = bindTransportSync(store, transport);

    try {
      // No-op when already on Mandelbrot: neither fractal settings nor ResetView fires.
      commands.setFractalKind(FRACTAL_MANDELBROT);
      assert.deepEqual(messages, []);

      // Switching Mandelbrot -> Julia emits CLIENT_FRACTAL_SETTINGS before CLIENT_RESET_VIEW.
      commands.setFractalKind(FRACTAL_JULIA);
      assert.deepEqual(messages, [
        {
          type: CLIENT_FRACTAL_SETTINGS,
          fractal: { fractal: FRACTAL_JULIA, cx: DEFAULT_JULIA_CX, cy: DEFAULT_JULIA_CY },
        },
        { type: CLIENT_RESET_VIEW },
      ]);

      // Selecting Julia again is a no-op and does not reset the user's current camera pose.
      messages.length = 0;
      commands.setFractalKind(FRACTAL_JULIA);
      assert.deepEqual(messages, []);

      // Live cx/cy edits update Julia parameters without emitting CLIENT_RESET_VIEW.
      store.setJuliaParams(-0.4, 0.6);
      assert.deepEqual(messages, [
        {
          type: CLIENT_FRACTAL_SETTINGS,
          fractal: { fractal: FRACTAL_JULIA, cx: -0.4, cy: 0.6 },
        },
      ]);

      // Switching Julia -> Mandelbrot emits CLIENT_FRACTAL_SETTINGS before CLIENT_RESET_VIEW.
      messages.length = 0;
      commands.setFractalKind(FRACTAL_MANDELBROT);
      assert.deepEqual(messages, [
        { type: CLIENT_FRACTAL_SETTINGS, fractal: { fractal: FRACTAL_MANDELBROT } },
        { type: CLIENT_RESET_VIEW },
      ]);

      // Explicit resetView dispatches CLIENT_RESET_VIEW.
      messages.length = 0;
      commands.resetView();
      assert.deepEqual(messages, [{ type: CLIENT_RESET_VIEW }]);
    } finally {
      unbind();
    }
  });

  void it("applies presets with resize-invariant CLIENT_SET_VIEW and zero intermediate CLIENT_RESET_VIEW", () => {
    const messages: ClientMessage[] = [];
    const transport: RenderTransport = {
      sendClientMessage: message => {
        messages.push(message);
      },
      sendOverlayResize: () => {},
      sendIndicatorSettings: () => {},
    };
    const store = new AppStateStore(createInitialAppState(SAMPLE_INIT));
    const commands = new ExplorerCommands(store, transport);
    const unbind = bindTransportSync(store, transport);

    const mandelbrotPreset: PresetDescriptor = {
      id: "seahorse_valley",
      name: "Seahorse Valley",
      subtitle: "Cusp spirals",
      fractal: { fractal: FRACTAL_MANDELBROT },
      view: { centerX: -0.745_428, centerY: 0.113_009, span: 6.0e-4, rotation: 0.35 },
    };
    const juliaPreset: PresetDescriptor = {
      id: "julia_douady_rabbit",
      name: "Douady Rabbit",
      subtitle: "c = -0.123 + 0.745i",
      fractal: { fractal: FRACTAL_JULIA, cx: -0.123, cy: 0.745 },
      view: { centerX: 0, centerY: 0, span: 3.0, rotation: 0 },
    };

    try {
      // Already on Mandelbrot: emits only CLIENT_SET_VIEW with zero redundant fractal command.
      commands.applyPreset(mandelbrotPreset);
      assert.deepEqual(messages, [
        {
          type: CLIENT_SET_VIEW,
          centerX: -0.745_428,
          centerY: 0.113_009,
          span: 6.0e-4,
          rotation: 0.35,
        },
      ]);

      // Switching to a Julia preset updates fractal + lastJulia and jumps directly to preset view.
      messages.length = 0;
      commands.applyPreset(juliaPreset);
      assert.deepEqual(messages, [
        {
          type: CLIENT_FRACTAL_SETTINGS,
          fractal: { fractal: FRACTAL_JULIA, cx: -0.123, cy: 0.745 },
        },
        {
          type: CLIENT_SET_VIEW,
          centerX: 0,
          centerY: 0,
          span: 3.0,
          rotation: 0,
        },
      ]);
      assert.deepEqual(store.getSnapshot().lastJulia, { cx: -0.123, cy: 0.745 });

      // Re-clicking the same Julia preset skips redundant fractal update but re-applies view.
      messages.length = 0;
      commands.applyPreset(juliaPreset);
      assert.deepEqual(messages, [
        {
          type: CLIENT_SET_VIEW,
          centerX: 0,
          centerY: 0,
          span: 3.0,
          rotation: 0,
        },
      ]);

      // Switching back to Mandelbrot preserves lastJulia and emits no CLIENT_RESET_VIEW bounce.
      messages.length = 0;
      commands.applyPreset(mandelbrotPreset);
      assert.deepEqual(messages, [
        {
          type: CLIENT_FRACTAL_SETTINGS,
          fractal: { fractal: FRACTAL_MANDELBROT },
        },
        {
          type: CLIENT_SET_VIEW,
          centerX: -0.745_428,
          centerY: 0.113_009,
          span: 6.0e-4,
          rotation: 0.35,
        },
      ]);
      assert.deepEqual(store.getSnapshot().lastJulia, { cx: -0.123, cy: 0.745 });
    } finally {
      unbind();
    }
  });
});
