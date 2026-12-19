import { assert } from "../core_protocol/assert.ts";
import { CLIENT_RESIZE, type ClientEnvelope } from "../core_protocol/protocol_api.ts";
import { decodeFrame, encodeFrameAck } from "../core_worker/frame_decoder.ts";
import { FramePresenter } from "../core_worker/frame_presenter.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_INIT,
  WORKER_OVERLAY_RESIZE,
} from "../core_worker/worker_api.ts";
import { parseServerMessage, readWorkerMessage } from "../core_worker/worker_transport.ts";

interface ClientState {
  readonly webSocket: WebSocket;
  readonly presenter: FramePresenter;
}

class FractalClient {
  readonly #renderFrame = (now: number): void => {
    this.#onAnimationFrame(now);
  };

  #state: ClientState | undefined = undefined;
  #socketAbort: AbortController | undefined = undefined;
  #rafScheduled = false;

  constructor() {
    globalThis.addEventListener("message", (event: MessageEvent<unknown>) => {
      this.#handleWorkerMessage(event);
    });
  }

  #handleWorkerMessage(event: MessageEvent<unknown>): void {
    const message = readWorkerMessage(event);
    switch (message.type) {
      case WORKER_INIT: {
        this.#init(message.fractalCanvas, message.overlayCanvas, message.pixelRatio);
        break;
      }
      case WORKER_OVERLAY_RESIZE: {
        assert(this.#state, "OVERLAY_RESIZE called before initialization");
        if (
          this.#state.presenter.resizeOverlay(message.width, message.height, message.pixelRatio)
        ) {
          this.#ensureRaf();
        }
        break;
      }
      case WORKER_INDICATOR_SETTINGS: {
        assert(this.#state, "INDICATOR_SETTINGS called before initialization");
        this.#state.presenter.setIndicators(message);
        this.#ensureRaf();
        break;
      }
      case WORKER_CLIENT_MESSAGE: {
        const { payload } = message;
        assert(this.#state, "CLIENT_MESSAGE called before initialization");
        if (
          payload.command.type === CLIENT_RESIZE
          && this.#state.presenter.resizeFractal(payload.command.width, payload.command.height)
        ) {
          this.#ensureRaf();
        }
        this.#sendClientEnvelope(payload);
        break;
      }
    }
  }

  #init(fractalCanvas: OffscreenCanvas, overlayCanvas: OffscreenCanvas, pixelRatio: number): void {
    this.#socketAbort?.abort();
    this.#state?.webSocket.close();
    const socketAbort = new AbortController();
    this.#socketAbort = socketAbort;

    const wsScheme = globalThis.location.protocol === "https:" ? "wss" : "ws";
    const webSocket = new WebSocket(`${wsScheme}://${globalThis.location.host}/ws/stream_fractal`);
    webSocket.binaryType = "arraybuffer";
    webSocket.addEventListener(
      "message",
      (event: MessageEvent<unknown>) => {
        this.#handleSocketMessage(event);
      },
      { signal: socketAbort.signal },
    );
    webSocket.addEventListener(
      "close",
      () => {
        this.#handleSocketClose();
      },
      { signal: socketAbort.signal },
    );

    const presenter = new FramePresenter({
      fractalCanvas,
      overlayCanvas,
      pixelRatio,
      onFramePainted: (frameSeq: number): void => {
        this.#sendFrameAck(frameSeq);
      },
    });

    this.#state = { webSocket, presenter };
  }

  #handleSocketMessage(event: MessageEvent<unknown>): void {
    if (typeof event.data === "string") {
      globalThis.postMessage(parseServerMessage(event.data));
      return;
    }
    if (!(event.data instanceof ArrayBuffer)) {
      throw new TypeError("Expected binary ArrayBuffer frame on WebSocket");
    }
    assert(this.#state, "handleSocketMessage called before initialization");
    this.#state.presenter.applyFrame(decodeFrame(event.data));
    this.#ensureRaf();
  }

  #handleSocketClose(): void {
    assert(this.#state, "handleSocketClose called before initialization");
    this.#state.presenter.clearOverlay();
    this.#ensureRaf();
  }

  #onAnimationFrame(now: number): void {
    this.#rafScheduled = false;
    if (this.#state?.presenter.paint(now)) {
      this.#ensureRaf();
    }
  }

  #ensureRaf(): void {
    if (this.#rafScheduled) {
      return;
    }
    this.#rafScheduled = true;
    globalThis.requestAnimationFrame(this.#renderFrame);
  }

  #sendFrameAck(frameSeq: number): void {
    assert(this.#state, "sendFrameAck called before initialization");
    const ws = this.#state.webSocket;
    if (ws.readyState === WebSocket.OPEN) {
      ws.send(encodeFrameAck(frameSeq));
    }
  }

  #sendClientEnvelope(envelope: ClientEnvelope): void {
    assert(this.#state, "sendClientEnvelope called before initialization");
    const ws = this.#state.webSocket;
    if (ws.readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify(envelope));
    }
  }
}

new FractalClient();
