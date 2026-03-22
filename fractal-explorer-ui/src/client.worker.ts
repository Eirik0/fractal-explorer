import type { ClientMessage, Settings } from "./api"

export type WorkerMessage =
  | { type: "init"; canvas: OffscreenCanvas }
  | { type: "resize"; width: number; height: number }
  | { type: "pan"; dx: number; dy: number }
  | { type: "zoom"; x: number; y: number; delta: number }
  // TODO: is there opportunity for simplification here?
  | Settings

interface ClientState {
  webSocket: WebSocket
  canvas: OffscreenCanvas
  canvasContext: OffscreenCanvasRenderingContext2D
  imageData: ImageData
  buffer: Uint32Array
}

class FractalClient {
  private state_: ClientState | undefined = undefined

  public handleMessage_ = (event: MessageEvent) => {
    const message = event.data as WorkerMessage
    switch (message.type) {
      case "init": {
        this.init_(message.canvas)
        break
      }
      case "resize": {
        this.updateCanvasSize_(message.width, message.height)
        this.sendResizeMessage_()
        break
      }
      case "pan": {
        this.sendPanMessage_(message.dx, message.dy)
        break
      }
      case "zoom": {
        this.sendZoomMessage_(message.x, message.y, message.delta)
        break
      }
      case "settings": {
        this.sendSettingsMessage_(message)
        break
      }
    }
  }

  private init_(canvas: OffscreenCanvas) {
    const canvasContext = canvas.getContext("2d")
    if (!canvasContext) throw new Error("Failed to get Offscreen 2D context")

    const wsProtocol = self.location.protocol === "https:" ? "wss" : "ws"
    const queryParameters = new URLSearchParams({
      width: canvas.width.toString(),
      height: canvas.height.toString(),
    })
    const webSocket = new WebSocket(`${wsProtocol}://${self.location.host}/ws/stream_fractal?${queryParameters.toString()}`)
    webSocket.binaryType = "arraybuffer"

    webSocket.addEventListener("message", event => {
      this.onSocketMessage_(event)
    })

    const imageData = canvasContext.createImageData(canvas.width, canvas.height)
    const buffer = new Uint32Array(imageData.data.buffer)

    this.state_ = { webSocket, canvas, canvasContext, imageData, buffer }
  }

  private onSocketMessage_(event: MessageEvent) {
    if (!this.state_) return
    const incomingImageBuffer = new Uint32Array(event.data as ArrayBuffer)
    // TODO: handle mismatched image sizes
    if (incomingImageBuffer.length === this.state_.buffer.length) {
      this.state_.buffer.set(incomingImageBuffer)
      this.state_.canvasContext.putImageData(this.state_.imageData, 0, 0)
    }
  }

  private updateCanvasSize_(width: number, height: number) {
    if (!this.state_) return
    this.state_.canvas.width = width
    this.state_.canvas.height = height
    this.state_.imageData = this.state_.canvasContext.createImageData(width, height)
    this.state_.buffer = new Uint32Array(this.state_.imageData.data.buffer)
  }

  private sendResizeMessage_() {
    if (this.state_?.webSocket.readyState !== WebSocket.OPEN) return
    const resizeMessage: ClientMessage = { type: "resize", width: this.state_.canvas.width, height: this.state_.canvas.height }
    this.state_.webSocket.send(JSON.stringify(resizeMessage))
  }

  private sendPanMessage_(dx: number, dy: number) {
    if (this.state_?.webSocket.readyState !== WebSocket.OPEN) return
    const panMessage: ClientMessage = { type: "pan", dx, dy }
    this.state_.webSocket.send(JSON.stringify(panMessage))
  }

  private sendZoomMessage_(x: number, y: number, delta: number) {
    if (this.state_?.webSocket.readyState !== WebSocket.OPEN) return
    const zoomMessage: ClientMessage = { type: "zoom", x, y, delta }
    this.state_.webSocket.send(JSON.stringify(zoomMessage))
  }

  private sendSettingsMessage_(settingsMessage: Settings) {
    if (this.state_?.webSocket.readyState !== WebSocket.OPEN) return
    this.state_.webSocket.send(JSON.stringify(settingsMessage))
  }
}

const client = new FractalClient()
self.addEventListener("message", client.handleMessage_)
