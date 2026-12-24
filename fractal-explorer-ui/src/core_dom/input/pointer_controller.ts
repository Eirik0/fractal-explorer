import { assert } from "../../core_protocol/assert.ts";
import { CLIENT_TRANSFORM_VIEW } from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { type Viewport } from "../viewport.ts";

const DOM_DELTA_LINE = 1;
const DOM_DELTA_PAGE = 2;
const LINE_DELTA_PIXELS = 32;
const WHEEL_ZOOM_SENSITIVITY = 0.001;
const MAX_WHEEL_ZOOM_FACTOR = 0.5;
const MIN_PINCH_DISTANCE_PX = 1;

interface PointerPoint {
  readonly x: number;
  readonly y: number;
}

interface PinchMetrics {
  readonly midX: number;
  readonly midY: number;
  readonly distance: number;
}

export function initializePointerController(
  transport: RenderTransport,
  stage: HTMLElement,
  viewport: Viewport,
): () => void {
  const controller = new PointerGestureController(transport, stage, viewport);
  return (): void => {
    controller.dispose();
  };
}

export function computeWheelZoomFactor(
  deltaY: number,
  deltaMode: number,
  pageHeight: number,
): number {
  const pixels = normalizeWheelPixels(deltaY, deltaMode, pageHeight);
  if (pixels === 0) {
    return 0;
  }
  const raw = -pixels * WHEEL_ZOOM_SENSITIVITY;
  return Math.max(-MAX_WHEEL_ZOOM_FACTOR, Math.min(MAX_WHEEL_ZOOM_FACTOR, raw));
}

export function computePinchZoomFactor(previousDistance: number, currentDistance: number): number {
  if (
    previousDistance < MIN_PINCH_DISTANCE_PX
    || currentDistance < MIN_PINCH_DISTANCE_PX
    || previousDistance === currentDistance
  ) {
    return 0;
  }
  return Math.log(currentDistance / previousDistance);
}

class PointerGestureController {
  readonly #transport: RenderTransport;
  readonly #stage: HTMLElement;
  readonly #viewport: Viewport;
  readonly #abort = new AbortController();
  readonly #pointers = new Map<number, PointerPoint>();
  #pinchAnchor: PinchMetrics | undefined = undefined;
  #pendingDx = 0;
  #pendingDy = 0;
  #rafId: number | undefined = undefined;

  constructor(transport: RenderTransport, stage: HTMLElement, viewport: Viewport) {
    this.#transport = transport;
    this.#stage = stage;
    this.#viewport = viewport;
    const { signal } = this.#abort;

    stage.addEventListener(
      "pointerdown",
      (event: PointerEvent) => {
        this.#handlePointerDown(event);
      },
      { signal },
    );
    stage.addEventListener(
      "pointermove",
      (event: PointerEvent) => {
        this.#handlePointerMove(event);
      },
      { signal },
    );

    const onPointerEnd = (event: PointerEvent): void => {
      this.#handlePointerEnd(event);
    };

    stage.addEventListener("pointerup", onPointerEnd, { signal });
    stage.addEventListener("pointercancel", onPointerEnd, { signal });
    stage.addEventListener("lostpointercapture", onPointerEnd, { signal });
    stage.addEventListener(
      "wheel",
      (event: WheelEvent) => {
        this.#handleWheel(event);
      },
      { passive: false, signal },
    );

    // Prevent Safari's non-standard gesture events on the stage from triggering page pinch-zoom.
    stage.addEventListener("gesturestart", preventGesture, { passive: false, signal });
    stage.addEventListener("gesturechange", preventGesture, { passive: false, signal });
  }

  public dispose(): void {
    this.#cancelScheduledFlush();
    this.#pointers.clear();
    this.#pinchAnchor = undefined;
    this.#pendingDx = 0;
    this.#pendingDy = 0;
    this.#abort.abort();
  }

  #handlePointerDown(event: PointerEvent): void {
    if (event.button !== 0 || this.#pointers.has(event.pointerId) || this.#pointers.size >= 2) {
      return;
    }
    if (this.#pointers.size === 1) {
      this.#flush();
    }
    this.#stage.setPointerCapture(event.pointerId);
    this.#pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    if (this.#pointers.size === 2) {
      this.#pinchAnchor = this.#readPinchMetrics();
    }
  }

  #handlePointerMove(event: PointerEvent): void {
    const previous = this.#pointers.get(event.pointerId);
    if (!previous) {
      return;
    }
    const next: PointerPoint = { x: event.clientX, y: event.clientY };
    this.#pointers.set(event.pointerId, next);

    if (this.#pinchAnchor !== undefined) {
      this.#scheduleFlush();
      return;
    }

    const scale = this.#viewport.getScale();
    const dx = (next.x - previous.x) * scale;
    const dy = (next.y - previous.y) * scale;
    if (dx === 0 && dy === 0) {
      return;
    }
    this.#pendingDx += dx;
    this.#pendingDy += dy;
    this.#scheduleFlush();
  }

  #handlePointerEnd(event: PointerEvent): void {
    if (!this.#pointers.has(event.pointerId)) {
      return;
    }
    this.#flush();
    this.#pointers.delete(event.pointerId);
    this.#pinchAnchor = undefined;
  }

  #handleWheel(event: WheelEvent): void {
    event.preventDefault();
    const factor = computeWheelZoomFactor(event.deltaY, event.deltaMode, globalThis.innerHeight);
    if (factor === 0) {
      return;
    }
    this.#flush();
    const scale = this.#viewport.getScale();
    this.#transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      anchored: {
        anchorX: event.clientX * scale,
        anchorY: event.clientY * scale,
        logScale: factor,
      },
    });
  }

  #scheduleFlush(): void {
    if (this.#rafId !== undefined) {
      return;
    }
    this.#rafId = globalThis.requestAnimationFrame(() => {
      this.#rafId = undefined;
      this.#flush();
    });
  }

  #flush(): void {
    this.#cancelScheduledFlush();
    if (this.#pinchAnchor !== undefined) {
      this.#flushPinch(this.#pinchAnchor);
      return;
    }
    if (this.#pendingDx === 0 && this.#pendingDy === 0) {
      return;
    }
    const dx = this.#pendingDx;
    const dy = this.#pendingDy;
    this.#pendingDx = 0;
    this.#pendingDy = 0;
    this.#transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      pan: { dx, dy },
    });
  }

  #flushPinch(anchor: PinchMetrics): void {
    const current = this.#readPinchMetrics();
    this.#pinchAnchor = current;

    const scale = this.#viewport.getScale();
    const panDx = (current.midX - anchor.midX) * scale;
    const panDy = (current.midY - anchor.midY) * scale;
    const logScale = computePinchZoomFactor(anchor.distance, current.distance);
    const hasPan = panDx !== 0 || panDy !== 0;
    const hasZoom = logScale !== 0;
    if (!hasPan && !hasZoom) {
      return;
    }
    this.#transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      ...(hasPan ? { pan: { dx: panDx, dy: panDy } } : {}),
      ...(hasZoom
        ? {
            anchored: {
              anchorX: current.midX * scale,
              anchorY: current.midY * scale,
              logScale,
            },
          }
        : {}),
    });
  }

  #cancelScheduledFlush(): void {
    if (this.#rafId !== undefined) {
      globalThis.cancelAnimationFrame(this.#rafId);
      this.#rafId = undefined;
    }
  }

  #readPinchMetrics(): PinchMetrics {
    const iterator = this.#pointers.values();
    const first = iterator.next().value;
    const second = iterator.next().value;
    assert(first && second, "Pinch metrics require two active pointers");
    return {
      midX: (first.x + second.x) * 0.5,
      midY: (first.y + second.y) * 0.5,
      distance: Math.hypot(second.x - first.x, second.y - first.y),
    };
  }
}

function normalizeWheelPixels(deltaY: number, deltaMode: number, pageHeight: number): number {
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

function preventGesture(event: Event): void {
  event.preventDefault();
}
