import { CLIENT_PAN, CLIENT_ZOOM } from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { type Viewport } from "./viewport.ts";

const DOM_DELTA_LINE = 1;
const DOM_DELTA_PAGE = 2;
const LINE_DELTA_PIXELS = 32;

export function initializeMouseController(
  transport: RenderTransport,
  canvas: HTMLCanvasElement,
  viewport: Viewport,
): () => void {
  const abort = new AbortController();
  const { signal } = abort;
  const panBatcher = new PanBatcher(transport);
  let activePointerId: number | undefined = undefined;
  let pointerX = 0;
  let pointerY = 0;

  const handlePointerEnd = (event: PointerEvent): void => {
    if (event.pointerId !== activePointerId) return;
    activePointerId = undefined;
    panBatcher.flush();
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
      panBatcher.add(dx, dy);
    },
    { signal },
  );

  canvas.addEventListener("pointerup", handlePointerEnd, { signal });
  canvas.addEventListener("pointercancel", handlePointerEnd, { signal });
  canvas.addEventListener("lostpointercapture", handlePointerEnd, { signal });
  canvas.addEventListener(
    "wheel",
    (event: WheelEvent) => {
      handleWheelEvent(event, transport, viewport, panBatcher);
    },
    { passive: false, signal },
  );

  return (): void => {
    panBatcher.cancel();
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

class PanBatcher {
  readonly #transport: RenderTransport;
  #pendingDx = 0;
  #pendingDy = 0;
  #rafId: number | undefined = undefined;

  constructor(transport: RenderTransport) {
    this.#transport = transport;
  }

  public add(dx: number, dy: number): void {
    this.#pendingDx += dx;
    this.#pendingDy += dy;
    if (this.#rafId !== undefined) {
      return;
    }
    this.#rafId = globalThis.requestAnimationFrame(() => {
      this.#rafId = undefined;
      this.flush();
    });
  }

  public flush(): void {
    if (this.#rafId !== undefined) {
      globalThis.cancelAnimationFrame(this.#rafId);
      this.#rafId = undefined;
    }
    if (this.#pendingDx === 0 && this.#pendingDy === 0) {
      return;
    }
    const dx = this.#pendingDx;
    const dy = this.#pendingDy;
    this.#pendingDx = 0;
    this.#pendingDy = 0;
    this.#transport.sendClientMessage({ type: CLIENT_PAN, dx, dy });
  }

  public cancel(): void {
    if (this.#rafId !== undefined) {
      globalThis.cancelAnimationFrame(this.#rafId);
      this.#rafId = undefined;
    }
    this.#pendingDx = 0;
    this.#pendingDy = 0;
  }
}

function handleWheelEvent(
  event: WheelEvent,
  transport: RenderTransport,
  viewport: Viewport,
  panBatcher: PanBatcher,
): void {
  event.preventDefault();
  const delta = normalizeWheelDelta(event.deltaY, event.deltaMode, globalThis.innerHeight);
  if (delta === 0) return;
  panBatcher.flush();
  const scale = viewport.getScale();
  transport.sendClientMessage({
    type: CLIENT_ZOOM,
    x: event.clientX * scale,
    y: event.clientY * scale,
    delta,
  });
}
