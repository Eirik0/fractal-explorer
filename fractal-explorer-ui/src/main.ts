import type { WorkerMessage } from "./client.worker"

const canvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas")
if (!canvas) throw new Error("Canvas element 'fractal-canvas' not found")
canvas.width = window.innerWidth
canvas.height = window.innerHeight
const offscreen = canvas.transferControlToOffscreen()

const worker = new Worker(new URL("client.worker.ts", import.meta.url), { type: "module" })

const initMessage: WorkerMessage = { type: "init", canvas: offscreen }
worker.postMessage(initMessage, [offscreen])

window.addEventListener("resize", () => {
  const resizeMessage: WorkerMessage = { type: "resize", width: window.innerWidth, height: window.innerHeight }
  worker.postMessage(resizeMessage)
})

window.addEventListener(
  "wheel",
  event => {
    event.preventDefault()
    const zoomMessage: WorkerMessage = { type: "zoom", x: event.clientX, y: event.clientY, delta: event.deltaY }
    worker.postMessage(zoomMessage)
  },
  { passive: false },
)
