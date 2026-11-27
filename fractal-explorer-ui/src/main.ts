import { type ServerInit, type WorkerMessage } from "./api";
import { assert } from "./assert";
import * as Message from "./message.types";
import { initializeMouseController } from "./mouse.controller";
import { initializeSettingsController } from "./settings/controller";
import { Viewport, getInitialCanvasSize } from "./viewport";

const canvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas");
assert(canvas, "Canvas element 'fractal-canvas' not found");
const [initialWidth, initialHeight] = getInitialCanvasSize();
canvas.width = initialWidth;
canvas.height = initialHeight;
const offscreen = canvas.transferControlToOffscreen();

const worker = new Worker(new URL("client.worker.ts", import.meta.url), { type: "module" });

worker.addEventListener(
  "message",
  (event: MessageEvent) => {
    const serverInit = event.data as ServerInit;
    const viewport = new Viewport(worker);
    initializeMouseController(worker, canvas, viewport);
    initializeSettingsController(worker, viewport, serverInit);
  },
  { once: true },
);

const initMessage: WorkerMessage = { type: Message.INIT, canvas: offscreen };
worker.postMessage(initMessage, [offscreen]);
