import { initializeKeyboardController } from "../core_dom/keyboard_controller.ts";
import { initializeMouseController } from "../core_dom/mouse_controller.ts";
import { initializeSettingsController } from "../core_dom/settings/controller.ts";
import { Viewport, getDevicePixelRatio, getInitialCanvasSize } from "../core_dom/viewport.ts";
import { assert } from "../core_protocol/assert.ts";
import { WORKER_INIT, type WorkerMessage } from "../core_worker/worker_api.ts";
import { createWorkerRenderTransport } from "../core_worker/worker_render_transport.ts";
import { readServerMessage } from "../core_worker/worker_transport.ts";

const fractalCanvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas");
const overlayCanvas = document.querySelector<HTMLCanvasElement>("#overlay-canvas");
assert(fractalCanvas && overlayCanvas, "Required canvas elements not found");

const initialPixelRatio = getDevicePixelRatio();
const { width: initialWidth, height: initialHeight } = getInitialCanvasSize(initialPixelRatio);
fractalCanvas.width = initialWidth;
fractalCanvas.height = initialHeight;
overlayCanvas.width = initialWidth;
overlayCanvas.height = initialHeight;

const offscreenFractal = fractalCanvas.transferControlToOffscreen();
const offscreenOverlay = overlayCanvas.transferControlToOffscreen();

const worker = new Worker(new URL("./client.ts", import.meta.url), { type: "module" });
const transport = createWorkerRenderTransport(worker);

worker.addEventListener(
  "message",
  (event: MessageEvent<unknown>) => {
    const message = readServerMessage(event);
    const viewport = new Viewport(transport);
    initializeMouseController(transport, fractalCanvas, viewport);
    initializeKeyboardController(transport);
    initializeSettingsController(transport, viewport, message);
  },
  { once: true },
);

const initMessage: WorkerMessage = {
  type: WORKER_INIT,
  fractalCanvas: offscreenFractal,
  overlayCanvas: offscreenOverlay,
  pixelRatio: initialPixelRatio,
};
worker.postMessage(initMessage, [offscreenFractal, offscreenOverlay]);
