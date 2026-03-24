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

// TODO: have an init method
new SettingsController(worker)

class MouseController {
  private isDragging_ = false
  private mouseX_ = 0
  private mouseY_ = 0

  constructor(private worker_: Worker) {}

  public initialize_() {
    globalThis.addEventListener("mousedown", this.handleMouseDown_)
    globalThis.addEventListener("mousemove", this.handleMouseMove_)
    globalThis.addEventListener("mouseup", this.handleMouseUp_)
    globalThis.addEventListener("wheel", this.handleWheel_, { passive: false })
  }

  private handleMouseDown_ = (event: MouseEvent) => {
    this.isDragging_ = true
    this.mouseX_ = event.clientX
    this.mouseY_ = event.clientY
  }

  private handleMouseMove_ = (event: MouseEvent) => {
    if (!this.isDragging_) return
    const dx = event.clientX - this.mouseX_
    const dy = event.clientY - this.mouseY_
    this.mouseX_ = event.clientX
    this.mouseY_ = event.clientY
    const panMessage: WorkerMessage = { type: "pan", dx, dy }
    this.worker_.postMessage(panMessage)
  }

  private handleMouseUp_ = (_event: MouseEvent) => {
    this.isDragging_ = false
  }

  private handleWheel_ = (event: WheelEvent) => {
    event.preventDefault()
    const zoomMessage: WorkerMessage = { type: "zoom", x: event.clientX, y: event.clientY, delta: event.deltaY }
    this.worker_.postMessage(zoomMessage)
  }
}

new MouseController(worker).initialize_()
