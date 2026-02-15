import type { ResizeEvent } from "./api"

export type WorkerMessage = { type: "init"; canvas: OffscreenCanvas } | { type: "resize"; width: number; height: number }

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
        this.resize(message.width, message.height)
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

  private sendResizeMessage() {
    if (this.state?.webSocket.readyState === WebSocket.OPEN) {
      const resizeEvent: ResizeEvent = { width: this.state.canvas.width, height: this.state.canvas.height }
      this.state.webSocket.send(JSON.stringify(resizeEvent))
    }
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

  private resize(width: number, height: number) {
    if (!this.state) return
    this.state.canvas.width = width
    this.state.canvas.height = height
    this.state.imageData = this.state.canvasContext.createImageData(width, height)
    this.state.buffer = new Uint32Array(this.state.imageData.data.buffer)
    this.sendResizeMessage()
  }
}

const client = new FractalClient()
self.addEventListener("message", client.handleMessage)
