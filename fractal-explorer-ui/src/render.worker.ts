import type { FractalConfig } from "./api"

export interface WorkerInitMessage {
  canvas: OffscreenCanvas
}

function isWorkerInitMessage(data: unknown): data is WorkerInitMessage {
  return typeof data === "object" && data !== null && (data as WorkerInitMessage).canvas instanceof OffscreenCanvas
}

self.addEventListener("message", (event: MessageEvent) => {
  if (isWorkerInitMessage(event.data)) {
    const canvas = event.data.canvas
    const { width, height } = canvas

    const canvasContext = canvas.getContext("2d")
    if (!canvasContext) throw new Error("Failed to get Offscreen 2D context")

    const canvasImageData = canvasContext.createImageData(width, height)
    const canvasImageBuffer = new Uint32Array(canvasImageData.data.buffer)

    // Connect to WebSocket
    const wsProtocol = self.location.protocol === "https:" ? "wss" : "ws"
    const socket = new WebSocket(`${wsProtocol}://${self.location.host}/ws/stream_fractal`)
    socket.binaryType = "arraybuffer"

    socket.addEventListener("open", () => {
      const config: FractalConfig = { width, height }
      socket.send(JSON.stringify(config))
    })

    socket.addEventListener("message", (event: MessageEvent) => {
      const incomingImageBuffer = new Uint32Array(event.data as ArrayBuffer)

      // This is enforcing that the image received is the same size as the canvas
      // TODO handle mismatched sizes
      if (incomingImageBuffer.length === canvasImageBuffer.length) {
        canvasImageBuffer.set(incomingImageBuffer)
        canvasContext.putImageData(canvasImageData, 0, 0)
      }
    })
  }
})
