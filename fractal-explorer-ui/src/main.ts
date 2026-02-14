import type { WorkerInitMessage } from "./render.worker"

const canvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas")
if (!canvas) throw new Error("Canvas element 'fractal-canvas' not found")

canvas.width = window.innerWidth
canvas.height = window.innerHeight

// Transfer control to offscreen
const offscreen = canvas.transferControlToOffscreen()
const worker = new Worker(new URL("render.worker.ts", import.meta.url), { type: "module" })

const message: WorkerInitMessage = { canvas: offscreen }

worker.postMessage(message, [offscreen])
