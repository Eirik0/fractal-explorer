import { type WorkerMessage } from "./api";
import * as Message from "./message.types";

class MouseController {
  private isDragging_ = false;
  private mouseX_ = 0;
  private mouseY_ = 0;

  constructor(private readonly worker_: Worker) {
    // TODO pass global this to avoid saying it so much?
    globalThis.addEventListener("mousedown", this.handleMouseDown_);
    globalThis.addEventListener("mousemove", this.handleMouseMove_);
    globalThis.addEventListener("mouseup", this.handleMouseUp_);
    globalThis.addEventListener("wheel", this.handleWheel_, { passive: false });
  }

  private readonly handleMouseDown_ = (event: MouseEvent) => {
    this.isDragging_ = true;
    this.mouseX_ = event.clientX;
    this.mouseY_ = event.clientY;
  };

  private readonly handleMouseMove_ = (event: MouseEvent) => {
    if (!this.isDragging_) return;
    // TODO local variables for clientX, clientY
    const dx = event.clientX - this.mouseX_;
    const dy = event.clientY - this.mouseY_;
    this.mouseX_ = event.clientX;
    this.mouseY_ = event.clientY;
    const panMessage: WorkerMessage = { type: Message.PAN, dx, dy };
    this.worker_.postMessage(panMessage);
  };

  private readonly handleMouseUp_ = (_event: MouseEvent) => {
    this.isDragging_ = false;
  };

  private readonly handleWheel_ = (event: WheelEvent) => {
    event.preventDefault();
    const zoomMessage: WorkerMessage = { type: Message.ZOOM, x: event.clientX, y: event.clientY, delta: event.deltaY };
    this.worker_.postMessage(zoomMessage);
  };
}

export function initializeMouseController(worker: Worker): void {
  new MouseController(worker);
}
