import { assert } from "../../core_protocol/assert.ts";
import { CLIENT_TRANSFORM_VIEW } from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { type Viewport } from "../viewport.ts";
import {
  type StagePoint,
  accumulateWheelLogScale,
  computeCenterRotationDelta,
  computeMarqueeGeometry,
  computeMarqueeTransform,
  computePinchRotationDelta,
  computePinchZoomFactor,
  computeWheelZoomFactor,
} from "./gesture_math.ts";
import { type MarqueeOverlay, createMarqueeOverlay } from "./marquee_dom.ts";

const DOUBLE_CLICK_ZOOM_FACTOR = Math.LN2;

interface StageBounds {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
}

interface PinchMetrics {
  readonly midX: number;
  readonly midY: number;
  readonly distance: number;
  readonly angle: number;
}

type ActiveDrag =
  | { readonly kind: "marquee"; readonly pointerId: number; readonly start: StagePoint }
  | { readonly kind: "rotate"; readonly pointerId: number; readonly lastPoint: StagePoint };

type PendingTransform =
  | { readonly kind: "pan"; readonly dx: number; readonly dy: number }
  | { readonly kind: "rotate"; readonly deltaRotation: number }
  | { readonly kind: "wheel"; readonly anchor: StagePoint; readonly logScale: number };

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

class PointerGestureController {
  readonly #transport: RenderTransport;
  readonly #stage: HTMLElement;
  readonly #viewport: Viewport;
  readonly #marqueeOverlay: MarqueeOverlay;
  readonly #abort = new AbortController();
  readonly #pointers = new Map<number, StagePoint>();

  #pinchAnchor: PinchMetrics | undefined = undefined;
  #activeDrag: ActiveDrag | undefined = undefined;
  #pending: PendingTransform | undefined = undefined;
  #rafId: number | undefined = undefined;

  constructor(transport: RenderTransport, stage: HTMLElement, viewport: Viewport) {
    this.#transport = transport;
    this.#stage = stage;
    this.#viewport = viewport;
    this.#marqueeOverlay = createMarqueeOverlay(stage);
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
    stage.addEventListener(
      "pointerup",
      (event: PointerEvent) => {
        this.#handlePointerUp(event);
      },
      { signal },
    );

    const onPointerCancel = (event: PointerEvent): void => {
      this.#handlePointerCancel(event);
    };

    stage.addEventListener("pointercancel", onPointerCancel, { signal });
    stage.addEventListener("lostpointercapture", onPointerCancel, { signal });
    stage.addEventListener(
      "wheel",
      (event: WheelEvent) => {
        this.#handleWheel(event);
      },
      { passive: false, signal },
    );
    stage.addEventListener(
      "dblclick",
      (event: MouseEvent) => {
        this.#handleDoubleClick(event);
      },
      { signal },
    );
    // Suppress macOS Ctrl+Click context menus while leaving physical/two-finger right-click intact.
    stage.addEventListener(
      "contextmenu",
      (event: MouseEvent) => {
        if (event.ctrlKey) {
          event.preventDefault();
        }
      },
      { signal },
    );

    // Prevent Safari's non-standard gesture events on the stage from triggering page pinch-zoom.
    stage.addEventListener("gesturestart", preventGesture, { passive: false, signal });
    stage.addEventListener("gesturechange", preventGesture, { passive: false, signal });

    globalThis.addEventListener(
      "keydown",
      (event: KeyboardEvent) => {
        this.#handleKeyDown(event);
      },
      { signal },
    );
  }

  public dispose(): void {
    this.#cancelScheduledFlush();
    this.#cancelMarquee();
    this.#marqueeOverlay.dispose();
    this.#pointers.clear();
    this.#pinchAnchor = undefined;
    this.#activeDrag = undefined;
    this.#pending = undefined;
    this.#abort.abort();
  }

  #handlePointerDown(event: PointerEvent): void {
    if (!this.#canStartPointer(event)) {
      return;
    }
    const point = toStagePoint(event, this.#readStageBounds());
    this.#flush();
    this.#stage.setPointerCapture(event.pointerId);
    if (this.#pointers.size === 0 && event.shiftKey) {
      this.#activeDrag = { kind: "marquee", pointerId: event.pointerId, start: point };
      return;
    }
    if (this.#pointers.size === 0 && event.ctrlKey) {
      this.#activeDrag = { kind: "rotate", pointerId: event.pointerId, lastPoint: point };
      return;
    }
    this.#pointers.set(event.pointerId, point);
    if (this.#pointers.size === 2) {
      this.#pinchAnchor = this.#readPinchMetrics();
    }
  }

  #handlePointerMove(event: PointerEvent): void {
    if (this.#activeDrag !== undefined) {
      if (event.pointerId === this.#activeDrag.pointerId) {
        this.#updateActiveDrag(this.#activeDrag, event);
      }
      return;
    }

    const previous = this.#pointers.get(event.pointerId);
    if (!previous) {
      return;
    }
    const next = toStagePoint(event, this.#readStageBounds());
    this.#pointers.set(event.pointerId, next);

    if (this.#pinchAnchor !== undefined) {
      this.#scheduleFlush();
      return;
    }
    this.#accumulatePan(previous, next);
  }

  #handlePointerUp(event: PointerEvent): void {
    if (this.#activeDrag?.pointerId === event.pointerId) {
      if (this.#activeDrag.kind === "marquee") {
        this.#commitMarquee(this.#activeDrag.start, event);
      } else {
        this.#endRotateDrag();
      }
      return;
    }
    this.#endPointer(event.pointerId);
  }

  #handlePointerCancel(event: PointerEvent): void {
    if (this.#activeDrag?.pointerId === event.pointerId) {
      if (this.#activeDrag.kind === "marquee") {
        this.#cancelMarquee();
      } else {
        this.#endRotateDrag();
      }
      return;
    }
    this.#endPointer(event.pointerId);
  }

  #handleKeyDown(event: KeyboardEvent): void {
    if (event.key === "Escape" && this.#activeDrag?.kind === "marquee") {
      event.preventDefault();
      this.#cancelMarquee();
    }
  }

  #handleWheel(event: WheelEvent): void {
    event.preventDefault();
    if (this.#activeDrag !== undefined || this.#pinchAnchor !== undefined) {
      return;
    }
    const bounds = this.#readStageBounds();
    const pageHeight = bounds.height > 0 ? bounds.height : globalThis.innerHeight;
    const factor = computeWheelZoomFactor(event.deltaY, event.deltaMode, pageHeight, event.ctrlKey);
    if (factor === 0) {
      return;
    }
    if (this.#pending !== undefined && this.#pending.kind !== "wheel") {
      this.#flush();
    }
    const previousLogScale = this.#pending?.kind === "wheel" ? this.#pending.logScale : 0;
    const logScale = accumulateWheelLogScale(previousLogScale, factor);
    if (logScale === 0) {
      this.#pending = undefined;
      return;
    }
    this.#pending = { kind: "wheel", anchor: toStagePoint(event, bounds), logScale };
    this.#scheduleFlush();
  }

  #handleDoubleClick(event: MouseEvent): void {
    if (
      event.button !== 0
      || event.ctrlKey
      || event.metaKey
      || event.shiftKey
      || this.#activeDrag !== undefined
    ) {
      return;
    }
    event.preventDefault();
    this.#flush();
    const point = toStagePoint(event, this.#readStageBounds());
    const scale = this.#viewport.getScale();
    this.#transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      anchored: {
        anchorX: point.x * scale,
        anchorY: point.y * scale,
        logScale: event.altKey ? -DOUBLE_CLICK_ZOOM_FACTOR : DOUBLE_CLICK_ZOOM_FACTOR,
      },
    });
  }

  #updateActiveDrag(active: ActiveDrag, event: PointerEvent): void {
    const bounds = this.#readStageBounds();
    const next = toStagePoint(event, bounds);
    if (active.kind === "marquee") {
      const geometry = computeMarqueeGeometry(active.start, next, bounds.width, bounds.height);
      if (!geometry || (geometry.selection.width === 0 && geometry.selection.height === 0)) {
        this.#marqueeOverlay.hide();
      } else {
        this.#marqueeOverlay.show(geometry.selection, geometry.frame);
      }
      return;
    }
    const delta = computeCenterRotationDelta(active.lastPoint, next, bounds.width, bounds.height);
    this.#activeDrag = { kind: "rotate", pointerId: active.pointerId, lastPoint: next };
    if (delta === 0) {
      return;
    }
    const nextRotation =
      (this.#pending?.kind === "rotate" ? this.#pending.deltaRotation : 0) + delta;
    if (nextRotation === 0) {
      this.#pending = undefined;
      return;
    }
    this.#pending = { kind: "rotate", deltaRotation: nextRotation };
    this.#scheduleFlush();
  }

  #accumulatePan(previous: StagePoint, next: StagePoint): void {
    if (this.#pending !== undefined && this.#pending.kind !== "pan") {
      this.#flush();
    }
    const scale = this.#viewport.getScale();
    const dx = (next.x - previous.x) * scale;
    const dy = (next.y - previous.y) * scale;
    if (dx === 0 && dy === 0) {
      return;
    }
    let nextDx = dx;
    let nextDy = dy;
    if (this.#pending?.kind === "pan") {
      nextDx += this.#pending.dx;
      nextDy += this.#pending.dy;
    }
    if (nextDx === 0 && nextDy === 0) {
      this.#pending = undefined;
      return;
    }
    this.#pending = { kind: "pan", dx: nextDx, dy: nextDy };
    this.#scheduleFlush();
  }

  #commitMarquee(start: StagePoint, event: PointerEvent): void {
    const bounds = this.#readStageBounds();
    const endPoint = toStagePoint(event, bounds);
    this.#cancelMarquee();
    const geometry = computeMarqueeGeometry(start, endPoint, bounds.width, bounds.height);
    if (!geometry) {
      return;
    }
    const command = computeMarqueeTransform(
      geometry,
      bounds.width,
      bounds.height,
      this.#viewport.getScale(),
    );
    if (command) {
      this.#transport.sendClientMessage(command);
    }
  }

  #cancelMarquee(): void {
    if (this.#activeDrag?.kind !== "marquee") {
      return;
    }
    this.#activeDrag = undefined;
    this.#marqueeOverlay.hide();
  }

  #endRotateDrag(): void {
    this.#flush();
    this.#activeDrag = undefined;
  }

  #endPointer(pointerId: number): void {
    if (!this.#pointers.has(pointerId)) {
      return;
    }
    this.#flush();
    this.#pointers.delete(pointerId);
    this.#pinchAnchor = undefined;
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
    const pending = this.#pending;
    if (pending === undefined) {
      return;
    }
    this.#pending = undefined;
    const scale = this.#viewport.getScale();
    switch (pending.kind) {
      case "pan": {
        this.#transport.sendClientMessage({
          type: CLIENT_TRANSFORM_VIEW,
          pan: { dx: pending.dx, dy: pending.dy },
        });
        break;
      }
      case "wheel": {
        this.#transport.sendClientMessage({
          type: CLIENT_TRANSFORM_VIEW,
          anchored: {
            anchorX: pending.anchor.x * scale,
            anchorY: pending.anchor.y * scale,
            logScale: pending.logScale,
          },
        });
        break;
      }
      case "rotate": {
        const bounds = this.#readStageBounds();
        if (bounds.width <= 0 || bounds.height <= 0) {
          return;
        }
        this.#transport.sendClientMessage({
          type: CLIENT_TRANSFORM_VIEW,
          anchored: {
            anchorX: bounds.width * 0.5 * scale,
            anchorY: bounds.height * 0.5 * scale,
            deltaRotation: pending.deltaRotation,
          },
        });
        break;
      }
    }
  }

  #flushPinch(anchor: PinchMetrics): void {
    const current = this.#readPinchMetrics();
    this.#pinchAnchor = current;

    const scale = this.#viewport.getScale();
    const panDx = (current.midX - anchor.midX) * scale;
    const panDy = (current.midY - anchor.midY) * scale;
    const logScale = computePinchZoomFactor(anchor.distance, current.distance);
    const deltaRotation = computePinchRotationDelta(
      anchor.angle,
      current.angle,
      anchor.distance,
      current.distance,
    );
    const hasPan = panDx !== 0 || panDy !== 0;
    const hasZoom = logScale !== 0;
    const hasRotation = deltaRotation !== 0;
    if (!hasPan && !hasZoom && !hasRotation) {
      return;
    }
    this.#transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      ...(hasPan ? { pan: { dx: panDx, dy: panDy } } : {}),
      ...(hasZoom || hasRotation
        ? {
            anchored: {
              anchorX: current.midX * scale,
              anchorY: current.midY * scale,
              ...(hasZoom ? { logScale } : {}),
              ...(hasRotation ? { deltaRotation } : {}),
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

  #canStartPointer(event: PointerEvent): boolean {
    return (
      event.button === 0
      && this.#activeDrag === undefined
      && !this.#pointers.has(event.pointerId)
      && this.#pointers.size < 2
      && !(event.shiftKey && event.ctrlKey)
    );
  }

  #readPinchMetrics(): PinchMetrics {
    const iterator = this.#pointers.values();
    const first = iterator.next().value;
    const second = iterator.next().value;
    assert(first && second, "Pinch metrics require two active pointers");
    const deltaX = second.x - first.x;
    const deltaY = second.y - first.y;
    return {
      midX: (first.x + second.x) * 0.5,
      midY: (first.y + second.y) * 0.5,
      distance: Math.hypot(deltaX, deltaY),
      angle: Math.atan2(deltaY, deltaX),
    };
  }

  #readStageBounds(): StageBounds {
    const rect = this.#stage.getBoundingClientRect();
    return { left: rect.left, top: rect.top, width: rect.width, height: rect.height };
  }
}

function toStagePoint(
  event: { readonly clientX: number; readonly clientY: number },
  bounds: StageBounds,
): StagePoint {
  return { x: event.clientX - bounds.left, y: event.clientY - bounds.top };
}

function preventGesture(event: Event): void {
  event.preventDefault();
}
