import {
  type ClientMessage,
  MSG_TYPE_INIT,
  MSG_TYPE_PAN,
  MSG_TYPE_RESIZE,
  MSG_TYPE_SETTINGS,
  MSG_TYPE_ZOOM,
  type WorkerMessage,
} from "./api"
import { assert } from "./assert"

interface ClientState {
  webSocket_: WebSocket
  canvas_: OffscreenCanvas
  canvasContext_: OffscreenCanvasRenderingContext2D
  imageData_: ImageData
  buffer_: Uint32Array
}

class FractalClient {
  private state_: ClientState | undefined = undefined
  // Queue to hold messages sent from the main thread while the WebSocket is still connecting
  private messageQueue_: ClientMessage[] = []

  public handleWorkerMessage_ = (event: MessageEvent) => {
    const message = event.data as WorkerMessage
    switch (message.type) {
      case MSG_TYPE_INIT: {
        this.init_(message.canvas)
        break
      }
      case MSG_TYPE_RESIZE: {
        this.updateCanvasSize_(message.width, message.height)
        this.sendClientMessage_(message)
        break
      }
      case MSG_TYPE_PAN:
      case MSG_TYPE_ZOOM:
      case MSG_TYPE_SETTINGS: {
        this.sendClientMessage_(message)
        break
      }
    }
  }

  private init_(canvas: OffscreenCanvas) {
    const canvasContext = canvas.getContext("2d")
    assert(canvasContext, "Failed to get Offscreen 2D context")

    const queryParameters = new URLSearchParams({
      width: canvas.width.toString(),
      height: canvas.height.toString(),
    })
    const webSocket = new WebSocket(`ws://${self.location.host}/ws/stream_fractal?${queryParameters.toString()}`)
    webSocket.binaryType = "arraybuffer"

    webSocket.addEventListener("message", event => {
      this.onSocketMessage_(event)
    })

    webSocket.addEventListener("open", () => {
      for (const message of this.messageQueue_.splice(0)) {
        this.sendClientMessage_(message)
      }
    })

    const imageData = canvasContext.createImageData(canvas.width, canvas.height)
    const buffer = new Uint32Array(imageData.data.buffer)

    this.state_ = {
      webSocket_: webSocket,
      canvas_: canvas,
      canvasContext_: canvasContext,
      imageData_: imageData,
      buffer_: buffer,
    }
  }

  private onSocketMessage_(event: MessageEvent) {
    assert(this.state_, "onSocketMessage_ called before initialization")
    const incomingImageBuffer = new Uint32Array(event.data as ArrayBuffer)
    // TODO: handle mismatched image sizes
    if (incomingImageBuffer.length === this.state_.buffer_.length) {
      this.state_.buffer_.set(incomingImageBuffer)
      this.state_.canvasContext_.putImageData(this.state_.imageData_, 0, 0)
    }
  }

  private updateCanvasSize_(width: number, height: number) {
    assert(this.state_, "updateCanvasSize_ called before initialization")
    this.state_.canvas_.width = width
    this.state_.canvas_.height = height
    this.state_.imageData_ = this.state_.canvasContext_.createImageData(width, height)
    this.state_.buffer_ = new Uint32Array(this.state_.imageData_.data.buffer)
  }

  private sendClientMessage_(message: ClientMessage) {
    assert(this.state_, "sendClientMessage_ called before initialization")
    const ws = this.state_.webSocket_
    const readyState = ws.readyState
    if (readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify(message))
    } else if (readyState === WebSocket.CONNECTING) {
      this.messageQueue_.push(message)
    }
  }
}

const client = new FractalClient()
self.addEventListener("message", client.handleWorkerMessage_)
