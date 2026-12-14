import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  CLIENT_RESET_VIEW,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_SCANLINE,
  SERVER_INIT,
  type ServerMessage,
} from "../protocol_api.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  type WorkerMessage,
} from "./worker_api.ts";
import {
  parseServerMessage,
  postClientMessage,
  readServerMessage,
  readWorkerMessage,
} from "./worker_transport.ts";

void describe("worker_transport boundary helpers", () => {
  void it("wraps ClientMessage payloads inside WORKER_CLIENT_MESSAGE envelopes", () => {
    const sent: unknown[] = [];
    const target = {
      postMessage(message: unknown): void {
        sent.push(message);
      },
    };

    postClientMessage(target, { type: CLIENT_RESET_VIEW });
    assert.deepEqual(sent, [
      {
        type: WORKER_CLIENT_MESSAGE,
        payload: { type: CLIENT_RESET_VIEW },
      },
    ]);
  });

  void it("narrows ServerMessage JSON strings and MessageEvent payloads", () => {
    const sampleServer: ServerMessage = {
      type: SERVER_INIT,
      threads: { maxThreads: 8, threadCount: 6 },
      fractal: { fractal: FRACTAL_MANDELBROT },
      maxIterations: 50_000,
      strategy: RENDER_STRATEGY_SCANLINE,
      passMask: 511,
      palette: [{ r: 1, g: 2, b: 3, steps: 64 }],
    };
    assert.deepEqual(parseServerMessage(JSON.stringify(sampleServer)), sampleServer);
    assert.deepEqual(
      readServerMessage({ data: sampleServer } as MessageEvent<unknown>),
      sampleServer,
    );

    const sampleWorker: WorkerMessage = {
      type: WORKER_INDICATOR_SETTINGS,
      renderIndicator: true,
      splitIndicator: false,
      completionIndicator: true,
    };
    assert.deepEqual(
      readWorkerMessage({ data: sampleWorker } as MessageEvent<unknown>),
      sampleWorker,
    );
  });
});
