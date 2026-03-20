import type { ClientMessage } from "./api"

export type WorkerMessage =
  | { type: "init"; canvas: OffscreenCanvas }
  | { type: "resize"; width: number; height: number }
  | { type: "pan"; dx: number; dy: number }
  | { type: "zoom"; x: number; y: number; delta: number }
  | { type: "settings"; maxIterations: number }

interface ClientState {
  webSocket: WebSocket
  canvas: OffscreenCanvas
  canvasContext: OffscreenCanvasRenderingContext2D
  imageData: ImageData
  buffer: Uint32Array
}

class FractalClient {
  private state: ClientState | undefined = undefined

  public handleMessage = (event: MessageEvent) => {
    const message = event.data as WorkerMessage
    switch (message.type) {
      case "init": {
        this.init(message.canvas)
        break
      }
      case "resize": {
        this.updateCanvasSize(message.width, message.height)
        this.sendResizeMessage()
        break
      }
      case "pan": {
        this.sendPanMessage(message.dx, message.dy)
        break
      }
      case "zoom": {
        this.sendZoomMessage(message.x, message.y, message.delta)
        break
      }
      case "settings": {
        this.sendSettingsMessage(message.maxIterations)
        break
      }
    }
  }

  private init(canvas: OffscreenCanvas) {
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
      this.onSocketMessage(event)
    })

    const imageData = canvasContext.createImageData(canvas.width, canvas.height)
    const buffer = new Uint32Array(imageData.data.buffer)

    this.state = { webSocket, canvas, canvasContext, imageData, buffer }
  }

  private onSocketMessage(event: MessageEvent) {
    if (!this.state) return
    const incomingImageBuffer = new Uint32Array(event.data as ArrayBuffer)
    // TODO: handle mismatched image sizes
    if (incomingImageBuffer.length === this.state.buffer.length) {
      this.state.buffer.set(incomingImageBuffer)
      this.state.canvasContext.putImageData(this.state.imageData, 0, 0)
    }
  }

  private updateCanvasSize(width: number, height: number) {
    if (!this.state) return
    this.state.canvas.width = width
    this.state.canvas.height = height
    this.state.imageData = this.state.canvasContext.createImageData(width, height)
    this.state.buffer = new Uint32Array(this.state.imageData.data.buffer)
  }

  private sendResizeMessage() {
    if (this.state?.webSocket.readyState !== WebSocket.OPEN) return
    const resizeMessage: ClientMessage = { type: "resize", width: this.state.canvas.width, height: this.state.canvas.height }
    this.state.webSocket.send(JSON.stringify(resizeMessage))
  }

  private sendPanMessage(dx: number, dy: number) {
    if (this.state?.webSocket.readyState !== WebSocket.OPEN) return
    const panMessage: ClientMessage = { type: "pan", dx, dy }
    this.state.webSocket.send(JSON.stringify(panMessage))
  }

  private sendZoomMessage(x: number, y: number, delta: number) {
    if (this.state?.webSocket.readyState !== WebSocket.OPEN) return
    const zoomMessage: ClientMessage = { type: "zoom", x, y, delta }
    this.state.webSocket.send(JSON.stringify(zoomMessage))
  }

  private sendSettingsMessage(maxIterations: number) {
    if (this.state?.webSocket.readyState !== WebSocket.OPEN) return
    const settingsMessage: ClientMessage = { type: "settings", maxIterations }
    this.state.webSocket.send(JSON.stringify(settingsMessage))
  }
}

const client = new FractalClient()
self.addEventListener("message", client.handleMessage)
