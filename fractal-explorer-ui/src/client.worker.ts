import { type ClientMessage, type ServerInit, type WorkerMessage } from "./api";
import { assert } from "./assert";
import * as Message from "./message.types";

interface ClientState {
  webSocket_: WebSocket;
  canvas_: OffscreenCanvas;
  canvasContext_: OffscreenCanvasRenderingContext2D;
  imageData_: ImageData;
  buffer_: Uint32Array;
}

class FractalClient {
  private state_: ClientState | undefined = undefined;
  // Queue to hold messages sent from the main thread while the WebSocket is still connecting
  private messageQueue_: ClientMessage[] = [];
  private frameRequested_ = false;

  public handleWorkerMessage_ = (event: MessageEvent) => {
    const message = event.data as WorkerMessage;
    switch (message.type) {
      case Message.INIT: {
        this.init_(message.canvas);
        break;
      }
      case Message.RESIZE: {
        this.updateCanvasSize_(message.width, message.height);
        this.sendClientMessage_(message);
        break;
      }
      case Message.PAN:
      case Message.ZOOM:
      case Message.FRACTAL_SETTINGS:
      case Message.RENDER_SETTINGS:
      case Message.COLOR_SETTINGS:
      case Message.THREAD_SETTINGS: {
        this.sendClientMessage_(message);
        break;
      }
    }
  };

  private init_(canvas: OffscreenCanvas) {
    const canvasContext = canvas.getContext("2d");
    assert(canvasContext, "Failed to get Offscreen 2D context");

    const queryParameters = new URLSearchParams({
      width: canvas.width.toString(),
      height: canvas.height.toString(),
    });
    const webSocket = new WebSocket(`ws://${self.location.host}/ws/stream_fractal?${queryParameters.toString()}`);
    webSocket.binaryType = "arraybuffer";

    webSocket.addEventListener("message", event => {
      this.onSocketMessage_(event);
    });

    webSocket.addEventListener("open", () => {
      for (const message of this.messageQueue_.splice(0)) {
        this.sendClientMessage_(message);
      }
    });

    const imageData = canvasContext.createImageData(canvas.width, canvas.height);
    const buffer = new Uint32Array(imageData.data.buffer);

    this.state_ = {
      webSocket_: webSocket,
      canvas_: canvas,
      canvasContext_: canvasContext,
      imageData_: imageData,
      buffer_: buffer,
    };
  }

  private onSocketMessage_(event: MessageEvent) {
    if (typeof event.data === "string") {
      const message = JSON.parse(event.data) as ServerInit;
      self.postMessage(message);
      return;
    }
    assert(this.state_, "onSocketMessage_ called before initialization");
    const incomingImageBuffer = new Uint32Array(event.data as ArrayBuffer);
    // TODO: handle mismatched image sizes
    if (incomingImageBuffer.length !== this.state_.buffer_.length) return;
    this.state_.buffer_.set(incomingImageBuffer);
    if (this.frameRequested_) return;
    this.frameRequested_ = true;
    globalThis.requestAnimationFrame(() => {
      assert(this.state_, "requestAnimationFrame callback called before initialization");
      this.state_.canvasContext_.putImageData(this.state_.imageData_, 0, 0);
      this.frameRequested_ = false;
    });
  }

  private updateCanvasSize_(width: number, height: number) {
    assert(this.state_, "updateCanvasSize_ called before initialization");
    this.state_.canvas_.width = width;
    this.state_.canvas_.height = height;
    this.state_.imageData_ = this.state_.canvasContext_.createImageData(width, height);
    this.state_.buffer_ = new Uint32Array(this.state_.imageData_.data.buffer);
  }

  private sendClientMessage_(message: ClientMessage) {
    assert(this.state_, "sendClientMessage_ called before initialization");
    const ws = this.state_.webSocket_;
    const readyState = ws.readyState;
    if (readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify(message));
    } else if (readyState === WebSocket.CONNECTING) {
      this.messageQueue_.push(message);
    }
  }
}

const client = new FractalClient();
self.addEventListener("message", client.handleWorkerMessage_);
