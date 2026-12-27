import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { AppStateStore, bindTransportSync, createInitialAppState } from "./app_state.ts";
import { DEFAULT_JULIA_CX, DEFAULT_JULIA_CY } from "./app_state_api.ts";
import { ExplorerCommands } from "./explorer_commands.ts";
import {
  CLIENT_FRACTAL_SETTINGS,
  CLIENT_RESET_VIEW,
  type ClientMessage,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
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
});
