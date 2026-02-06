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

    const context = canvas.getContext("2d")
    if (!context) throw new Error("Failed to get Offscreen 2D context")

    const imageData = context.createImageData(width, height)

    // Connect to WebSocket
    const wsProtocol = self.location.protocol === "https:" ? "wss" : "ws"
    const socket = new WebSocket(`${wsProtocol}://${self.location.host}/ws/stream_fractal`)
    socket.binaryType = "arraybuffer"

    socket.addEventListener("message", (event: MessageEvent) => {
      const buffer = new Uint8Array(event.data as ArrayBuffer)

      // This is enforcing that the image received is the same size as the canvas
      // TODO handle mismatched sizes
      if (buffer.length === imageData.data.length) {
        imageData.data.set(buffer)
        context.putImageData(imageData, 0, 0)
      }
    })
  }
})
