import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import {
  CLIENT_COLOR_SETTINGS,
  CLIENT_FRACTAL_SETTINGS,
  CLIENT_PAN,
  CLIENT_RENDER_SETTINGS,
  CLIENT_RESET_VIEW,
  CLIENT_RESIZE,
  CLIENT_THREAD_SETTINGS,
  CLIENT_ZOOM,
  type ClientMessage,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
  RENDER_STRATEGY_FLOOD_FILL_DEPTH_FIRST,
  RENDER_STRATEGY_SCANLINE,
  SERVER_INIT,
  type ServerMessage,
} from "./protocol_api.ts";

const GOLDEN_CLIENT_MESSAGES_URL = new URL(
  "../../../crates/fractal_state/src/client-messages.golden.json",
  import.meta.url,
);
const GOLDEN_SERVER_MESSAGES_URL = new URL(
  "../../../crates/fractal_state/src/server-messages.golden.json",
  import.meta.url,
);

void describe("Emitted protocol_api golden wire contract", () => {
  void it("round-trips every TypeScript ClientMessage variant against client-messages.golden.json", () => {
    const expected = JSON.parse(readFileSync(GOLDEN_CLIENT_MESSAGES_URL, "utf8")) as unknown[];
    const messages: readonly ClientMessage[] = [
      { type: CLIENT_RESIZE, width: 1920, height: 1080 },
      { type: CLIENT_PAN, dx: 12.5, dy: -4.25 },
      { type: CLIENT_ZOOM, x: 400.5, y: 300.25, delta: -120.5 },
      { type: CLIENT_FRACTAL_SETTINGS, fractal: { fractal: FRACTAL_MANDELBROT } },
      {
        type: CLIENT_FRACTAL_SETTINGS,
        fractal: { fractal: FRACTAL_JULIA, cx: -0.8, cy: 0.156 },
      },
      {
        type: CLIENT_RENDER_SETTINGS,
        maxIterations: 50_000,
        strategy: RENDER_STRATEGY_FLOOD_FILL_DEPTH_FIRST,
        passMask: 1045,
      },
      { type: CLIENT_COLOR_SETTINGS, palette: [{ r: 0, g: 128, b: 255, steps: 256 }] },
      { type: CLIENT_THREAD_SETTINGS, threadCount: 16 },
      { type: CLIENT_RESET_VIEW },
    ];

    const roundTripped = JSON.parse(JSON.stringify(messages)) as unknown[];
    assert.deepEqual(roundTripped, expected);
  });

  void it("round-trips every TypeScript ServerMessage variant against server-messages.golden.json", () => {
    const expected = JSON.parse(readFileSync(GOLDEN_SERVER_MESSAGES_URL, "utf8")) as unknown[];
    const messages: readonly ServerMessage[] = [
      {
        type: SERVER_INIT,
        threads: { maxThreads: 8, threadCount: 6 },
        fractal: { fractal: FRACTAL_MANDELBROT },
        maxIterations: 100_000,
        strategy: RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
        passMask: 511,
        palette: [{ r: 0, g: 7, b: 100, steps: 32 }],
      },
      {
        type: SERVER_INIT,
        threads: { maxThreads: 4, threadCount: 2 },
        fractal: { fractal: FRACTAL_JULIA, cx: -0.8, cy: 0.156 },
        maxIterations: 25_000,
        strategy: RENDER_STRATEGY_SCANLINE,
        passMask: 33,
        palette: [{ r: 12, g: 34, b: 56, steps: 128 }],
      },
    ];

    const roundTripped = JSON.parse(JSON.stringify(messages)) as unknown[];
    assert.deepEqual(roundTripped, expected);
  });
});
