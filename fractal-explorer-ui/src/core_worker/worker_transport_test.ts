import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_SCANLINE,
  SERVER_INIT,
  type ServerMessage,
} from "../core_protocol/protocol_api.ts";
import { OVERLAY_COLOR_MONOCHROME } from "../core_protocol/transport_api.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_INIT,
  WORKER_OVERLAY_RESIZE,
  WORKER_RENDER_ACTIVITY,
  type WorkerMessage,
} from "./worker_api.ts";
import {
  parseServerMessage,
  parseWorkerRenderActivity,
  readServerMessage,
  readWorkerMessage,
} from "./worker_transport.ts";

void describe("worker_transport boundary helpers", () => {
  void it("narrows ServerMessage JSON strings and MessageEvent payloads", () => {
    const sampleServer: ServerMessage = {
      type: SERVER_INIT,
      threads: { maxThreads: 8, threadCount: 6 },
      fractal: { fractal: FRACTAL_MANDELBROT },
      maxIterations: 50_000,
      strategy: RENDER_STRATEGY_SCANLINE,
      passMask: 511,
      palette: [{ r: 1, g: 2, b: 3, steps: 64 }],
      presets: [],
    };
    assert.deepEqual(parseServerMessage(JSON.stringify(sampleServer)), sampleServer);
    assert.deepEqual(
      readServerMessage({ data: sampleServer } as MessageEvent<unknown>),
      sampleServer,
    );

    const sampleWorker: WorkerMessage = {
      type: WORKER_INDICATOR_SETTINGS,
      highContrast: false,
      renderIndicator: true,
      cursorTrails: false,
      activeRegions: false,
      splitIndicator: false,
      completionIndicator: true,
      colorMode: OVERLAY_COLOR_MONOCHROME,
      fadeDurationMs: 550,
    };
    assert.deepEqual(
      readWorkerMessage({ data: sampleWorker } as MessageEvent<unknown>),
      sampleWorker,
    );
  });

  void it("parses shared WORKER_RENDER_ACTIVITY payloads and rejects disjoint tags and malformed values", () => {
    assert.deepEqual(parseWorkerRenderActivity({ type: WORKER_RENDER_ACTIVITY, active: true }), {
      type: WORKER_RENDER_ACTIVITY,
      active: true,
    });
    assert.deepEqual(parseWorkerRenderActivity({ type: WORKER_RENDER_ACTIVITY, active: false }), {
      type: WORKER_RENDER_ACTIVITY,
      active: false,
    });

    for (const disjointTag of [
      WORKER_INIT,
      WORKER_OVERLAY_RESIZE,
      WORKER_INDICATOR_SETTINGS,
      WORKER_CLIENT_MESSAGE,
      10,
      12,
      SERVER_INIT,
    ]) {
      assert.equal(parseWorkerRenderActivity({ type: disjointTag, active: true }), undefined);
    }

    for (const malformed of [
      undefined,
      "4",
      4,
      {},
      { type: WORKER_RENDER_ACTIVITY },
      { type: WORKER_RENDER_ACTIVITY, active: 1 },
      { type: WORKER_RENDER_ACTIVITY, active: "true" },
    ]) {
      assert.equal(parseWorkerRenderActivity(malformed), undefined);
    }
  });
});
