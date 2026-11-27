import { type ServerInit, type WorkerMessage } from "./api";
import { assert } from "./assert";
import * as Message from "./message.types";
import { initializeMouseController } from "./mouse.controller";
import { initializeSettingsController } from "./settings/controller";

const canvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas");
assert(canvas, "Canvas element 'fractal-canvas' not found");
canvas.width = globalThis.innerWidth;
canvas.height = globalThis.innerHeight;
const offscreen = canvas.transferControlToOffscreen();

const worker = new Worker(new URL("client.worker.ts", import.meta.url), { type: "module" });

const sendResize = () => {
  const resizeMessage: WorkerMessage = {
    type: Message.RESIZE,
    width: globalThis.innerWidth,
    height: globalThis.innerHeight,
  };
  worker.postMessage(resizeMessage);
};

worker.addEventListener(
  "message",
  (event: MessageEvent) => {
    const serverInit = event.data as ServerInit;
    sendResize();
    globalThis.addEventListener("resize", sendResize);
    initializeMouseController(worker);
    initializeSettingsController(worker, serverInit.maxThreads);
  },
  { once: true },
);

const initMessage: WorkerMessage = { type: Message.INIT, canvas: offscreen };
worker.postMessage(initMessage, [offscreen]);
