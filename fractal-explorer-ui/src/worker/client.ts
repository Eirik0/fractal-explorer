import { assert } from "../assert.ts";
import { CLIENT_RESIZE, type ClientMessage } from "../protocol_api.ts";
import { decodeFrame } from "./frame_decoder.ts";
import { OverlayRenderer } from "./overlay_renderer.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_INIT,
  WORKER_OVERLAY_RESIZE,
} from "./worker_api.ts";
import { parseServerMessage, readWorkerMessage } from "./worker_transport.ts";

interface ClientState {
  readonly webSocket: WebSocket;
  readonly fractalCanvas: OffscreenCanvas;
  readonly fractalContext: OffscreenCanvasRenderingContext2D;
  imageData: ImageData;
  buffer: Uint32Array;
  readonly overlay: OverlayRenderer;
}

class FractalClient {
  readonly #renderFrame = (now: number): void => {
    this.#paintFrame(now);
  };

  #state: ClientState | undefined = undefined;
  #socketAbort: AbortController | undefined = undefined;
  #frameRequested = false;
  #fractalDirty = false;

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
        if (this.#state.overlay.resize(message.width, message.height, message.pixelRatio)) {
          this.#scheduleFrame();
        }
        break;
      }
      case WORKER_INDICATOR_SETTINGS: {
        assert(this.#state, "INDICATOR_SETTINGS called before initialization");
        this.#state.overlay.setIndicators(
          message.renderIndicator,
          message.splitIndicator,
          message.completionIndicator,
        );
        this.#scheduleFrame();
        break;
      }
      case WORKER_CLIENT_MESSAGE: {
        const { payload } = message;
        if (payload.type === CLIENT_RESIZE) {
          this.#updateFractalSize(payload.width, payload.height);
        }
        this.#sendClientMessage(payload);
        break;
      }
    }
  }

  #init(fractalCanvas: OffscreenCanvas, overlayCanvas: OffscreenCanvas, pixelRatio: number): void {
    this.#socketAbort?.abort();
    this.#state?.webSocket.close();
    const socketAbort = new AbortController();
    this.#socketAbort = socketAbort;

    const fractalContext = fractalCanvas.getContext("2d");
    assert(fractalContext, "Failed to get fractal Offscreen 2D context");
    const overlay = new OverlayRenderer(overlayCanvas, pixelRatio);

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

    const imageData = fractalContext.createImageData(fractalCanvas.width, fractalCanvas.height);
    const buffer = new Uint32Array(imageData.data.buffer);

    this.#state = {
      webSocket,
      fractalCanvas,
      fractalContext,
      imageData,
      buffer,
      overlay,
    };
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
    const frame = decodeFrame(event.data);
    if (
      frame.width !== this.#state.fractalCanvas.width
      || frame.height !== this.#state.fractalCanvas.height
    ) {
      return;
    }

    this.#state.buffer.set(frame.pixels);
    this.#fractalDirty = true;
    this.#state.overlay.updateTelemetry(frame, globalThis.performance.now());
    this.#scheduleFrame();
  }

  #handleSocketClose(): void {
    assert(this.#state, "handleSocketClose called before initialization");
    this.#state.overlay.clear();
    this.#scheduleFrame();
  }

  #updateFractalSize(width: number, height: number): void {
    assert(this.#state, "updateFractalSize called before initialization");
    if (this.#state.fractalCanvas.width === width && this.#state.fractalCanvas.height === height) {
      return;
    }
    this.#state.fractalCanvas.width = width;
    this.#state.fractalCanvas.height = height;
    this.#state.imageData = this.#state.fractalContext.createImageData(width, height);
    this.#state.buffer = new Uint32Array(this.#state.imageData.data.buffer);
    this.#fractalDirty = false;
    this.#state.overlay.clear();
    this.#scheduleFrame();
  }

  #paintFrame(now: number): void {
    this.#frameRequested = false;
    assert(this.#state, "paintFrame called before initialization");

    if (this.#fractalDirty) {
      this.#state.fractalContext.putImageData(this.#state.imageData, 0, 0);
      this.#fractalDirty = false;
    }

    const keepAnimating = this.#state.overlay.render(
      now,
      this.#state.fractalCanvas.width,
      this.#state.fractalCanvas.height,
    );
    if (keepAnimating) {
      this.#scheduleFrame();
    }
  }

  #scheduleFrame(): void {
    if (this.#frameRequested) return;
    this.#frameRequested = true;
    globalThis.requestAnimationFrame(this.#renderFrame);
  }

  #sendClientMessage(message: ClientMessage): void {
    assert(this.#state, "sendClientMessage called before initialization");
    const ws = this.#state.webSocket;
    if (ws.readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify(message));
    }
  }
}

new FractalClient();
