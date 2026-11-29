import { type WorkerMessage } from "./api.ts";
import * as Message from "./message.types.ts";
import { type Viewport } from "./viewport.ts";

const DOM_DELTA_LINE = 1;
const DOM_DELTA_PAGE = 2;
const LINE_DELTA_PIXELS = 32;

export function normalizeWheelDelta(deltaY: number, deltaMode: number, pageHeight: number): number {
  switch (deltaMode) {
    case DOM_DELTA_LINE: {
      return deltaY * LINE_DELTA_PIXELS;
    }
    case DOM_DELTA_PAGE: {
      return deltaY * pageHeight;
    }
    default: {
      return deltaY;
    }
  }
}

class MouseController {
  private readonly worker_: Worker;
  private readonly canvas_: HTMLCanvasElement;
  private readonly viewport_: Viewport;
  private activePointerId_: number | undefined = undefined;
  private pointerX_ = 0;
  private pointerY_ = 0;

  constructor(worker: Worker, canvas: HTMLCanvasElement, viewport: Viewport) {
    this.worker_ = worker;
    this.canvas_ = canvas;
    this.viewport_ = viewport;
    this.canvas_.addEventListener("pointerdown", this.handlePointerDown_);
    this.canvas_.addEventListener("pointermove", this.handlePointerMove_);
    this.canvas_.addEventListener("pointerup", this.handlePointerEnd_);
    this.canvas_.addEventListener("pointercancel", this.handlePointerEnd_);
    this.canvas_.addEventListener("lostpointercapture", this.handlePointerEnd_);
    this.canvas_.addEventListener("wheel", this.handleWheel_, { passive: false });
  }

  private readonly handlePointerDown_ = (event: PointerEvent): void => {
    if (this.activePointerId_ !== undefined || event.button !== 0) return;
    this.activePointerId_ = event.pointerId;
    this.pointerX_ = event.clientX;
    this.pointerY_ = event.clientY;
    this.canvas_.setPointerCapture(event.pointerId);
  };

  private readonly handlePointerMove_ = (event: PointerEvent): void => {
    if (event.pointerId !== this.activePointerId_) return;
    const scale = this.viewport_.getScale_();
    const dx = (event.clientX - this.pointerX_) * scale;
    const dy = (event.clientY - this.pointerY_) * scale;
    this.pointerX_ = event.clientX;
    this.pointerY_ = event.clientY;
    if (dx === 0 && dy === 0) return;
    const panMessage: WorkerMessage = { type: Message.PAN, dx, dy };
    this.worker_.postMessage(panMessage);
  };

  private readonly handlePointerEnd_ = (event: PointerEvent): void => {
    if (event.pointerId !== this.activePointerId_) return;
    this.activePointerId_ = undefined;
  };

  private readonly handleWheel_ = (event: WheelEvent): void => {
    event.preventDefault();
    const delta = normalizeWheelDelta(event.deltaY, event.deltaMode, globalThis.innerHeight);
    if (delta === 0) return;
    const scale = this.viewport_.getScale_();
    const zoomMessage: WorkerMessage = {
      type: Message.ZOOM,
      x: event.clientX * scale,
      y: event.clientY * scale,
      delta,
    };
    this.worker_.postMessage(zoomMessage);
  };
}

export function initializeMouseController(worker: Worker, canvas: HTMLCanvasElement, viewport: Viewport): void {
  new MouseController(worker, canvas, viewport);
}
