import { type ServerInit, type WorkerMessage } from "./api.ts";
import { assert } from "./assert.ts";
import * as Message from "./message.types.ts";
import { initializeMouseController } from "./mouse.controller.ts";
import { initializeSettingsController } from "./settings/controller.ts";
import { Viewport, getDevicePixelRatio, getInitialCanvasSize } from "./viewport.ts";

const fractalCanvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas");
const overlayCanvas = document.querySelector<HTMLCanvasElement>("#overlay-canvas");
assert(fractalCanvas && overlayCanvas, "Required canvas elements not found");

const initialPixelRatio = getDevicePixelRatio();
const [initialWidth, initialHeight] = getInitialCanvasSize(initialPixelRatio);
fractalCanvas.width = initialWidth;
fractalCanvas.height = initialHeight;
overlayCanvas.width = initialWidth;
overlayCanvas.height = initialHeight;

const offscreenFractal = fractalCanvas.transferControlToOffscreen();
const offscreenOverlay = overlayCanvas.transferControlToOffscreen();

const worker = new Worker(new URL("client.worker.ts", import.meta.url), { type: "module" });

worker.addEventListener(
  "message",
  (event: MessageEvent) => {
    const serverInit = event.data as ServerInit;
    const viewport = new Viewport(worker);
    initializeMouseController(worker, fractalCanvas, viewport);
    initializeSettingsController(worker, viewport, serverInit);
  },
  { once: true },
);

const initMessage: WorkerMessage = {
  type: Message.INIT,
  fractalCanvas: offscreenFractal,
  overlayCanvas: offscreenOverlay,
  pixelRatio: initialPixelRatio,
};
worker.postMessage(initMessage, [offscreenFractal, offscreenOverlay]);
