import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { CLIENT_RESET_VIEW, CLIENT_TRANSFORM_VIEW } from "../core_protocol/protocol_api.ts";
import { OVERLAY_COLOR_THREAD } from "../core_protocol/transport_api.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_OVERLAY_RESIZE,
} from "./worker_api.ts";
import { createWorkerRenderTransport } from "./worker_render_transport.ts";

void describe("createWorkerRenderTransport", () => {
  void it("stamps monotonic sequence numbers and wraps all RenderTransport calls into typed WorkerMessage envelopes", () => {
    const sent: unknown[] = [];
    const transport = createWorkerRenderTransport({
      postMessage(message: unknown): void {
        sent.push(message);
      },
    });

    transport.sendClientMessage({ type: CLIENT_RESET_VIEW });
    transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      pan: { dx: 2, dy: -3 },
    });
    transport.sendOverlayResize({ width: 1200, height: 800, pixelRatio: 2 });
    transport.sendIndicatorSettings({
      highContrast: true,
      renderIndicator: true,
      cursorTrails: true,
      activeRegions: false,
      splitIndicator: false,
      completionIndicator: true,
      colorMode: OVERLAY_COLOR_THREAD,
      fadeDurationMs: 750,
    });
    assert.deepEqual(sent, [
      {
        type: WORKER_CLIENT_MESSAGE,
        payload: { seq: 1, command: { type: CLIENT_RESET_VIEW } },
      },
      {
        type: WORKER_CLIENT_MESSAGE,
        payload: {
          seq: 2,
          command: {
            type: CLIENT_TRANSFORM_VIEW,
            pan: { dx: 2, dy: -3 },
          },
        },
      },
      {
        type: WORKER_OVERLAY_RESIZE,
        width: 1200,
        height: 800,
        pixelRatio: 2,
      },
      {
        type: WORKER_INDICATOR_SETTINGS,
        highContrast: true,
        renderIndicator: true,
        cursorTrails: true,
        activeRegions: false,
        splitIndicator: false,
        completionIndicator: true,
        colorMode: OVERLAY_COLOR_THREAD,
        fadeDurationMs: 750,
      },
    ]);
  });
});
