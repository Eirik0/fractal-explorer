import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import { CLIENT_RESIZE, WEBSOCKET_CLOSE_SUPERSEDED } from "../../src/core_protocol/protocol_api.ts";
import {
  DEFAULT_OVERLAY_FADE_MS,
  OVERLAY_COLOR_MONOCHROME,
} from "../../src/core_protocol/transport_api.ts";
import {
  FRAME_HEADER_WORDS,
  FRAME_PASS_PROGRESS_OFFSET_WORDS,
  FRAME_POSE_OFFSET_WORDS,
  FRAME_SURFACE_EPOCH_WORD,
} from "../../src/core_worker/frame_api.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_INIT,
  WORKER_OVERLAY_RESIZE,
} from "../../src/core_worker/worker_api.ts";
import {
  CONNECTION_SUPERSEDED,
  SERVER_CONNECTION_STATUS,
  SERVER_WORKER_RECONNECT,
} from "../../src/server/workers/client_api.ts";
import {
  GOLDEN_CLIENT_MESSAGES_URL,
  createSampleServerInit,
  findBuiltAssetUrl,
} from "./testing/bundle_assets.ts";
import { FakeOffscreenCanvas } from "./testing/fake_dom.ts";
import { FakeWebSocket, type Listener } from "./testing/fake_transport.ts";
import { withPatchedGlobals } from "./testing/global_patch.ts";

void describe("Oxc production server worker smoke tests", () => {
  void it("executes the Oxc-minified worker bundle cleanly and preserves unmangled ClientMessage JSON", async () => {
    const createdSockets: FakeWebSocket[] = [];
    const goldenRaw = JSON.parse(readFileSync(GOLDEN_CLIENT_MESSAGES_URL, "utf8")) as unknown[];
    const workerListeners: Listener[] = [];
    const postedToMain: unknown[] = [];
    const rafQueue: ((now: number) => void)[] = [];

    class CapturingWebSocket extends FakeWebSocket {
      constructor(url: string) {
        super(url);
        createdSockets.push(this);
      }
    }

    await withPatchedGlobals(
      [
        ["OffscreenCanvas", FakeOffscreenCanvas],
        ["WebSocket", CapturingWebSocket],
        ["location", { protocol: "http:", host: "127.0.0.1:3000" }],
        [
          "addEventListener",
          (type: string, listener: Listener): void => {
            if (type === "message") workerListeners.push(listener);
          },
        ],
        [
          "postMessage",
          (message: unknown): void => {
            postedToMain.push(message);
          },
        ],
        [
          "requestAnimationFrame",
          (callback: (now: number) => void): number => {
            rafQueue.push(callback);
            return rafQueue.length;
          },
        ],
      ],
      async () => {
        const workerHref = findBuiltAssetUrl("client-", ".js").href;
        await import(`${workerHref}?smoke=worker`);

        assert.equal(workerListeners.length, 1);
        const dispatchWorker = workerListeners[0];
        assert.ok(dispatchWorker);

        const fractalCanvas = new FakeOffscreenCanvas(1, 1);
        const overlayCanvas = new FakeOffscreenCanvas(1, 1);
        dispatchWorker({
          data: {
            type: WORKER_INIT,
            fractalCanvas,
            overlayCanvas,
            pixelRatio: 1,
          },
        });

        assert.equal(createdSockets.length, 1);
        const socket = createdSockets[0];
        assert.ok(socket);
        assert.equal(socket.url, "ws://127.0.0.1:3000/ws/stream_fractal");
        assert.equal(socket.binaryType, "arraybuffer");

        const sampleInit = createSampleServerInit();
        socket.emitMessage(JSON.stringify(sampleInit));
        assert.deepEqual(postedToMain, [sampleInit]);

        const goldenEnvelopes = goldenRaw as readonly {
          readonly seq: number;
          readonly command: unknown;
        }[];
        for (const entry of goldenEnvelopes) {
          dispatchWorker({ data: { type: WORKER_CLIENT_MESSAGE, command: entry.command } });
          while (rafQueue.length > 0) {
            rafQueue.shift()?.(16);
          }
        }
        assert.deepEqual(
          socket.sentPayloads.map(raw => JSON.parse(raw) as unknown),
          goldenRaw,
        );

        dispatchWorker({
          data: {
            type: WORKER_CLIENT_MESSAGE,
            command: { type: CLIENT_RESIZE, width: 1, height: 1 },
          },
        });
        dispatchWorker({
          data: {
            type: WORKER_OVERLAY_RESIZE,
            width: 1,
            height: 1,
            pixelRatio: 1,
          },
        });
        dispatchWorker({
          data: {
            type: WORKER_INDICATOR_SETTINGS,
            highContrast: false,
            renderIndicator: true,
            cursorTrails: false,
            activeRegions: false,
            splitIndicator: false,
            completionIndicator: true,
            colorMode: OVERLAY_COLOR_MONOCHROME,
            fadeDurationMs: DEFAULT_OVERLAY_FADE_MS,
          },
        });

        // Header: [frameSeq=7, renderId=1, ackSeq=10, passIndex=6, completed=64, enabled=64, w=1,
        // h=1, cursors=0, splits=0, completedRects=0, tiles=1, centerX=0.0, centerY=0.0,
        // scaleInv=1.0, rotation=0.0, passProgress=[0..0, 255, 0..0]] + tile [0, 0, 1, 1, pixel].
        const frameWords = new Uint32Array(FRAME_HEADER_WORDS + 5);
        frameWords.set([7, 1, 10, 6, 64, 64, 1, 1, 0, 0, 0, 1], 0);
        const poseView = new DataView(frameWords.buffer, FRAME_POSE_OFFSET_WORDS * 4, 32);
        poseView.setFloat64(0, 0, true);
        poseView.setFloat64(8, 0, true);
        poseView.setFloat64(16, 1, true);
        poseView.setFloat64(24, 0, true);
        frameWords.set([0, 255 << 16, 0, 0], FRAME_PASS_PROGRESS_OFFSET_WORDS);
        frameWords[FRAME_SURFACE_EPOCH_WORD] = 1;
        frameWords.set([0, 0, 1, 1, 0xff1e_140a], FRAME_HEADER_WORDS);
        socket.emitMessage(frameWords.buffer);
        while (rafQueue.length > 0) {
          const nextFrame = rafQueue.shift();
          nextFrame?.(16);
        }

        assert.ok(fractalCanvas.context.drawImageCalls.length >= 1);
        const layerCanvas = fractalCanvas.context.drawImageCalls.at(-1);
        assert.ok(layerCanvas);
        const drawn = layerCanvas.context.putImageDataCalls.at(-1);
        assert.ok(drawn);
        assert.deepEqual([...drawn.imageData.data], [10, 20, 30, 255]);
        assert.equal(drawn.dirtyX, 0);
        assert.equal(drawn.dirtyY, 0);
        assert.equal(drawn.dirtyWidth, 1);
        assert.equal(drawn.dirtyHeight, 1);
        assert.equal(socket.sentBinaryPayloads.length, 1);
        const ackBuffer = socket.sentBinaryPayloads[0];
        assert.ok(ackBuffer);
        assert.equal(new DataView(ackBuffer).getUint32(0, true), 7);

        // Superseded close (4000) notifies main thread without auto-reconnect; forced reconnect
        // opens a fresh socket and replays cached CLIENT_RESIZE on ServerInit.
        socket.emitClose(WEBSOCKET_CLOSE_SUPERSEDED);
        assert.deepEqual(postedToMain.at(-1), {
          type: SERVER_CONNECTION_STATUS,
          status: CONNECTION_SUPERSEDED,
        });
        assert.equal(createdSockets.length, 1);

        dispatchWorker({ data: { type: SERVER_WORKER_RECONNECT, force: true } });
        assert.equal(createdSockets.length, 2);
        const reconnectedSocket = createdSockets[1];
        assert.ok(reconnectedSocket);
        reconnectedSocket.emitMessage(JSON.stringify(sampleInit));
        assert.deepEqual(
          reconnectedSocket.sentPayloads.map(raw => JSON.parse(raw) as unknown),
          [{ seq: 0, command: { type: CLIENT_RESIZE, width: 1, height: 1 } }],
        );
      },
    );
  });
});
