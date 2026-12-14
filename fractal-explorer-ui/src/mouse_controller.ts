import { CLIENT_PAN, CLIENT_ZOOM } from "./protocol_api.ts";
import { type Viewport } from "./viewport.ts";
import { postClientMessage } from "./worker/worker_transport.ts";

const DOM_DELTA_LINE = 1;
const DOM_DELTA_PAGE = 2;
const LINE_DELTA_PIXELS = 32;

export function initializeMouseController(
  worker: Worker,
  canvas: HTMLCanvasElement,
  viewport: Viewport,
): () => void {
  const abort = new AbortController();
  const { signal } = abort;
  let activePointerId: number | undefined = undefined;
  let pointerX = 0;
  let pointerY = 0;

  const handlePointerEnd = (event: PointerEvent): void => {
    if (event.pointerId !== activePointerId) return;
    activePointerId = undefined;
  };

  canvas.addEventListener(
    "pointerdown",
    (event: PointerEvent) => {
      if (activePointerId !== undefined || event.button !== 0) return;
      activePointerId = event.pointerId;
      pointerX = event.clientX;
      pointerY = event.clientY;
      canvas.setPointerCapture(event.pointerId);
    },
    { signal },
  );

  canvas.addEventListener(
    "pointermove",
    (event: PointerEvent) => {
      if (event.pointerId !== activePointerId) return;
      const scale = viewport.getScale();
      const dx = (event.clientX - pointerX) * scale;
      const dy = (event.clientY - pointerY) * scale;
      pointerX = event.clientX;
      pointerY = event.clientY;
      if (dx === 0 && dy === 0) return;
      postClientMessage(worker, { type: CLIENT_PAN, dx, dy });
    },
    { signal },
  );

  canvas.addEventListener("pointerup", handlePointerEnd, { signal });
  canvas.addEventListener("pointercancel", handlePointerEnd, { signal });
  canvas.addEventListener("lostpointercapture", handlePointerEnd, { signal });

  canvas.addEventListener(
    "wheel",
    (event: WheelEvent) => {
      event.preventDefault();
      const delta = normalizeWheelDelta(event.deltaY, event.deltaMode, globalThis.innerHeight);
      if (delta === 0) return;
      const scale = viewport.getScale();
      postClientMessage(worker, {
        type: CLIENT_ZOOM,
        x: event.clientX * scale,
        y: event.clientY * scale,
        delta,
      });
    },
    { passive: false, signal },
  );

  return (): void => {
    abort.abort();
  };
}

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
