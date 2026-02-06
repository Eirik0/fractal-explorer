const canvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas")
if (!canvas) throw new Error("Canvas element 'fractal-canvas' not found")

const context = canvas.getContext("2d")
if (!context) throw new Error("Failed to get 2D context")

// Create an ImageData object to hold the pixel buffer
// 800x600 resolution
const width = 800
const height = 600
const imageData = context.createImageData(width, height)

// Connect to WebSocket
const wsProtocol = globalThis.location.protocol === "https:" ? "wss" : "ws"
const socket = new WebSocket(`${wsProtocol}://${globalThis.location.host}/ws/stream_fractal`)
// Use "arraybuffer" to handle binary data efficiently
socket.binaryType = "arraybuffer"

socket.addEventListener("message", (event: MessageEvent) => {
  // event.data is an ArrayBuffer
  const buffer = new Uint8Array(event.data as ArrayBuffer)

  // Copy the received bytes into the Canvas ImageData
  // (Assumes server sends exactly width * height * 4 bytes)
  if (buffer.length === imageData.data.length) {
    imageData.data.set(buffer)
    context.putImageData(imageData, 0, 0)
  }
})
