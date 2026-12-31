import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import { NATIVE_RESOLUTION_PASS_INDEX, PASS_LABELS, PASS_SPECS } from "./pass_labels.ts";
import {
  CLIENT_COLOR_SETTINGS,
  CLIENT_FRACTAL_SETTINGS,
  CLIENT_RENDER_SETTINGS,
  CLIENT_RESET_VIEW,
  CLIENT_RESIZE,
  CLIENT_SET_VIEW,
  CLIENT_THREAD_SETTINGS,
  CLIENT_TRANSFORM_VIEW,
  type ClientEnvelope,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  MAX_COLOR_STEPS,
  MAX_ITERATIONS,
  MIN_COLOR_STEPS,
  MIN_ITERATIONS,
  PASS_COUNT,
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

const RUST_PASSES_URL = new URL(
  "../../../crates/fractal_engine/src/render/pass.rs",
  import.meta.url,
);

void describe("Emitted protocol_api golden wire contract", () => {
  void it("round-trips every TypeScript ClientEnvelope variant against client-messages.golden.json", () => {
    const expected = JSON.parse(readFileSync(GOLDEN_CLIENT_MESSAGES_URL, "utf8")) as unknown[];
    const envelopes: readonly ClientEnvelope[] = [
      { seq: 1, command: { type: CLIENT_RESIZE, width: 1920, height: 1080 } },
      {
        seq: 2,
        command: {
          type: CLIENT_TRANSFORM_VIEW,
          pan: { dx: 12.5, dy: -4.25 },
          anchored: {
            anchorX: 400.5,
            anchorY: 300.25,
            logScale: 0.125,
            deltaRotation: -0.25,
          },
        },
      },
      {
        seq: 3,
        command: {
          type: CLIENT_SET_VIEW,
          centerX: -0.75,
          centerY: 0.125,
          span: 2.5,
          rotation: 0.5,
        },
      },
      {
        seq: 4,
        command: { type: CLIENT_FRACTAL_SETTINGS, fractal: { fractal: FRACTAL_MANDELBROT } },
      },
      {
        seq: 5,
        command: {
          type: CLIENT_FRACTAL_SETTINGS,
          fractal: { fractal: FRACTAL_JULIA, cx: -0.8, cy: 0.156 },
        },
      },
      {
        seq: 6,
        command: {
          type: CLIENT_RENDER_SETTINGS,
          maxIterations: 50_000,
          strategy: RENDER_STRATEGY_FLOOD_FILL_DEPTH_FIRST,
          passMask: 1045,
        },
      },
      {
        seq: 7,
        command: {
          type: CLIENT_COLOR_SETTINGS,
          palette: [{ r: 0, g: 128, b: 255, steps: 256 }],
        },
      },
      { seq: 8, command: { type: CLIENT_THREAD_SETTINGS, threadCount: 16 } },
      { seq: 9, command: { type: CLIENT_RESET_VIEW } },
    ];

    const roundTripped = JSON.parse(JSON.stringify(envelopes)) as unknown[];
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
        passMask: 1023,
        palette: [{ r: 0, g: 7, b: 100, steps: 32 }],
        presets: [
          {
            id: "seahorse_valley",
            name: "Seahorse Valley",
            subtitle: "Cusp spirals",
            fractal: { fractal: FRACTAL_MANDELBROT },
            view: { centerX: -0.745_428, centerY: 0.113_009, span: 0.000_6, rotation: 0.35 },
          },
        ],
      },
      {
        type: SERVER_INIT,
        threads: { maxThreads: 4, threadCount: 2 },
        fractal: { fractal: FRACTAL_JULIA, cx: -0.8, cy: 0.156 },
        maxIterations: 25_000,
        strategy: RENDER_STRATEGY_SCANLINE,
        passMask: 33,
        palette: [{ r: 12, g: 34, b: 56, steps: 128 }],
        presets: [
          {
            id: "julia_spiral_galaxy",
            name: "Spiral Galaxy",
            subtitle: "c = -0.8 + 0.156i",
            fractal: { fractal: FRACTAL_JULIA, cx: -0.8, cy: 0.156 },
            view: { centerX: 0.25, centerY: -0.25, span: 3.2, rotation: -0.5 },
          },
        ],
      },
    ];

    const roundTripped = JSON.parse(JSON.stringify(messages)) as unknown[];
    assert.deepEqual(roundTripped, expected);
  });

  void it("preserves emitted wire numeric bounds and Rust PASSES parity", () => {
    const rustPassSource = readFileSync(RUST_PASSES_URL, "utf8");
    const rustPasses = [
      ...rustPassSource.matchAll(/RenderPass\s*\{\s*step:\s*(\d+),\s*samples:\s*(\d+)\s*\}/gu),
    ].map(match => ({
      step: Number(match[1]),
      samples: Number(match[2]),
    }));

    assert.equal(rustPasses.length, PASS_COUNT);
    assert.equal(PASS_SPECS.length, PASS_COUNT);
    assert.equal(PASS_LABELS.length, PASS_COUNT);
    for (let index = 0; index < PASS_COUNT; index += 1) {
      const rustPass = rustPasses[index];
      const tsPass = PASS_SPECS[index];
      assert.ok(rustPass && tsPass);
      assert.equal(
        tsPass.sampleWeight,
        (rustPass.samples * rustPass.samples) / (rustPass.step * rustPass.step),
      );
      const expectedLabel =
        rustPass.step > 1
          ? `1/${(rustPass.step * rustPass.step).toString()}`
          : `${(rustPass.samples * rustPass.samples).toString()}x`;
      assert.equal(tsPass.label, expectedLabel);
      assert.equal(PASS_LABELS[index], expectedLabel);
    }
    assert.equal(PASS_SPECS[NATIVE_RESOLUTION_PASS_INDEX]?.label, "1x");
    assert.equal(PASS_SPECS[NATIVE_RESOLUTION_PASS_INDEX]?.sampleWeight, 1);

    assert.equal(MIN_ITERATIONS, 1);
    assert.equal(MAX_ITERATIONS, 10_000_000);
    assert.equal(MIN_COLOR_STEPS, 1);
    assert.equal(MAX_COLOR_STEPS, 4_096);
  });
});
