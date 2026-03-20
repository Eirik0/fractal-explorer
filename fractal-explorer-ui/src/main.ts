import type { WorkerMessage } from "./client.worker"
import { SettingsController } from "./settings"

const canvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas")
if (!canvas) throw new Error("Canvas element 'fractal-canvas' not found")
canvas.width = globalThis.innerWidth
canvas.height = globalThis.innerHeight
const offscreen = canvas.transferControlToOffscreen()

const worker = new Worker(new URL("client.worker.ts", import.meta.url), { type: "module" })

const initMessage: WorkerMessage = { type: "init", canvas: offscreen }
worker.postMessage(initMessage, [offscreen])

globalThis.addEventListener("resize", () => {
  const resizeMessage: WorkerMessage = { type: "resize", width: globalThis.innerWidth, height: globalThis.innerHeight }
  worker.postMessage(resizeMessage)
})

new SettingsController(worker).initialize()

class MouseController {
  private isDragging = false
  private mouseX = 0
  private mouseY = 0

  constructor(private worker: Worker) {}

  public initialize() {
    globalThis.addEventListener("mousedown", this.handleMouseDown)
    globalThis.addEventListener("mousemove", this.handleMouseMove)
    globalThis.addEventListener("mouseup", this.handleMouseUp)
    globalThis.addEventListener("wheel", this.handleWheel, { passive: false })
  }

  private handleMouseDown = (event: MouseEvent) => {
    this.isDragging = true
    this.mouseX = event.clientX
    this.mouseY = event.clientY
  }

  private handleMouseMove = (event: MouseEvent) => {
    if (!this.isDragging) return
    const dx = event.clientX - this.mouseX
    const dy = event.clientY - this.mouseY
    this.mouseX = event.clientX
    this.mouseY = event.clientY
    const panMessage: WorkerMessage = { type: "pan", dx, dy }
    this.worker.postMessage(panMessage)
  }

  private handleMouseUp = (_event: MouseEvent) => {
    this.isDragging = false
  }

  private handleWheel = (event: WheelEvent) => {
    event.preventDefault()
    const zoomMessage: WorkerMessage = { type: "zoom", x: event.clientX, y: event.clientY, delta: event.deltaY }
    this.worker.postMessage(zoomMessage)
  }
}

new MouseController(worker).initialize()
