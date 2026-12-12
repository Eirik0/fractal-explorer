import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import { type ClientMessage } from "./api.ts";
import * as Fractal from "./fractal.types.ts";
import * as Message from "./message.types.ts";
import * as Strategy from "./strategy.types.ts";

const GOLDEN_CLIENT_MESSAGES_URL = new URL(
  "../../crates/fractal_state/src/client-messages.golden.json",
  import.meta.url,
);

void describe("ClientMessage golden wire contract", () => {
  void it("round-trips every TypeScript ClientMessage variant against the shared Rust JSON golden fixture", () => {
    const expected = JSON.parse(readFileSync(GOLDEN_CLIENT_MESSAGES_URL, "utf8")) as unknown[];
    const messages: readonly ClientMessage[] = [
      { type: Message.RESIZE, width: 1920, height: 1080 },
      { type: Message.PAN, dx: 12.5, dy: -4.25 },
      { type: Message.ZOOM, x: 400.5, y: 300.25, delta: -120.5 },
      { type: Message.FRACTAL_SETTINGS, fractal: Fractal.MANDELBROT },
      { type: Message.FRACTAL_SETTINGS, fractal: Fractal.JULIA, cx: -0.8, cy: 0.156 },
      {
        type: Message.RENDER_SETTINGS,
        maxIterations: 50_000,
        strategy: Strategy.FLOOD_FILL_DEPTH_FIRST,
        passMask: 1045,
      },
      { type: Message.COLOR_SETTINGS, palette: [{ r: 0, g: 128, b: 255, steps: 256 }] },
      { type: Message.THREAD_SETTINGS, threadCount: 16 },
      { type: Message.RESET_VIEW },
    ];

    const roundTripped = JSON.parse(JSON.stringify(messages)) as unknown[];
    assert.deepEqual(roundTripped, expected);
  });
});
