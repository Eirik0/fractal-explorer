import { MSG_TYPE_INIT, MSG_TYPE_RESIZE, type WorkerMessage } from "./api"
import { assert } from "./assert"
import { initializeMouseController } from "./mouse.controller"
import { initializeSettingsController } from "./settings.controller"

const canvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas")
assert(canvas, "Canvas element 'fractal-canvas' not found")
canvas.width = globalThis.innerWidth
canvas.height = globalThis.innerHeight
const offscreen = canvas.transferControlToOffscreen()

const worker = new Worker(new URL("client.worker.ts", import.meta.url), { type: "module" })

const initMessage: WorkerMessage = { type: MSG_TYPE_INIT, canvas: offscreen }
worker.postMessage(initMessage, [offscreen])

globalThis.addEventListener("resize", () => {
  const resizeMessage: WorkerMessage = {
    type: MSG_TYPE_RESIZE,
    width: globalThis.innerWidth,
    height: globalThis.innerHeight,
  }
  worker.postMessage(resizeMessage)
})

initializeMouseController(worker)
initializeSettingsController(worker)
