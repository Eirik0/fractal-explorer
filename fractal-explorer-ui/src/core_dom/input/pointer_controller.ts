import { CLIENT_TRANSFORM_VIEW } from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { type Viewport } from "../viewport.ts";
import {
  type PinchDelta,
  type StagePoint,
  accumulateWheelLogScale,
  computeCenterRotationDelta,
  computeMarqueeGeometry,
  computeMarqueeTransform,
  computeWheelZoomFactor,
} from "./gesture_math.ts";
import { type MarqueeOverlay, createMarqueeOverlay } from "./marquee_dom.ts";
import { TouchGestureController } from "./touch_gesture.ts";

const DOUBLE_CLICK_ZOOM_FACTOR = Math.LN2;

interface StageBounds {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
}

type ActiveDrag =
  | { readonly kind: "pan"; readonly pointerId: number; readonly lastPoint: StagePoint }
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
  readonly #touch = new TouchGestureController();
  readonly #abort = new AbortController();

  #activeDrag: ActiveDrag | undefined = undefined;
  #pending: PendingTransform | undefined = undefined;
  #lastPointerType: string | undefined = undefined;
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
    this.#touch.cancelAll();
    this.#activeDrag = undefined;
    this.#pending = undefined;
    this.#lastPointerType = undefined;
    this.#abort.abort();
  }

  #handlePointerDown(event: PointerEvent): void {
    this.#lastPointerType = event.pointerType;
    if (event.pointerType === "touch") {
      this.#handleTouchDown(event);
      return;
    }
    if (
      event.button !== 0
      || this.#activeDrag !== undefined
      || this.#touch.hasActiveTouches
      || (event.shiftKey && event.ctrlKey)
    ) {
      return;
    }
    this.#touch.cancelAll();
    const point = toStagePoint(event, this.#readStageBounds());
    this.#flush();
    this.#stage.setPointerCapture(event.pointerId);
    if (event.shiftKey) {
      this.#activeDrag = { kind: "marquee", pointerId: event.pointerId, start: point };
      return;
    }
    if (event.ctrlKey) {
      this.#activeDrag = { kind: "rotate", pointerId: event.pointerId, lastPoint: point };
      return;
    }
    this.#activeDrag = { kind: "pan", pointerId: event.pointerId, lastPoint: point };
  }

  #handleTouchDown(event: PointerEvent): void {
    if (event.button !== 0 || this.#activeDrag !== undefined) {
      return;
    }
    if (!this.#touch.canAcceptPointer(event.pointerId)) {
      this.#touch.onExtraTouchDown();
      return;
    }
    const point = toStagePoint(event, this.#readStageBounds());
    this.#flush();
    this.#stage.setPointerCapture(event.pointerId);
    this.#touch.onTouchDown(event.pointerId, point, event.timeStamp);
  }

  #handlePointerMove(event: PointerEvent): void {
    if (this.#touch.hasPointer(event.pointerId)) {
      const next = toStagePoint(event, this.#readStageBounds());
      const intent = this.#touch.onTouchMove(event.pointerId, next);
      if (intent?.kind === "pan") {
        this.#accumulatePanDelta(intent.dx, intent.dy);
      } else if (intent?.kind === "pinch") {
        this.#scheduleFlush();
      }
      return;
    }
    if (this.#activeDrag?.pointerId === event.pointerId) {
      this.#updateActiveDrag(this.#activeDrag, event);
    }
  }

  #handlePointerUp(event: PointerEvent): void {
    if (this.#touch.hasPointer(event.pointerId)) {
      this.#flush();
      const point = toStagePoint(event, this.#readStageBounds());
      const tapZoom = this.#touch.onTouchUp(event.pointerId, point, event.timeStamp);
      if (tapZoom) {
        this.#emitAnchoredZoom(tapZoom.anchor, tapZoom.logScale);
      }
      return;
    }
    this.#finishActiveDrag(event, "commit");
  }

  #handlePointerCancel(event: PointerEvent): void {
    if (this.#touch.hasPointer(event.pointerId)) {
      this.#flush();
      this.#touch.onTouchCancel(event.pointerId);
      return;
    }
    this.#finishActiveDrag(event, "cancel");
  }

  #handleKeyDown(event: KeyboardEvent): void {
    if (event.key === "Escape" && this.#activeDrag?.kind === "marquee") {
      event.preventDefault();
      this.#cancelMarquee();
    }
  }

  #handleWheel(event: WheelEvent): void {
    event.preventDefault();
    if (this.#isWheelBlocked()) {
      return;
    }
    this.#touch.cancelAll();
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
      this.#lastPointerType === "touch"
      || event.button !== 0
      || event.ctrlKey
      || event.metaKey
      || event.shiftKey
      || this.#activeDrag !== undefined
      || this.#touch.hasActiveTouches
    ) {
      return;
    }
    event.preventDefault();
    this.#touch.cancelAll();
    this.#flush();
    this.#emitAnchoredZoom(
      toStagePoint(event, this.#readStageBounds()),
      event.altKey ? -DOUBLE_CLICK_ZOOM_FACTOR : DOUBLE_CLICK_ZOOM_FACTOR,
    );
  }

  #emitAnchoredZoom(anchor: StagePoint, logScale: number): void {
    const scale = this.#viewport.getScale();
    this.#transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      anchored: {
        anchorX: anchor.x * scale,
        anchorY: anchor.y * scale,
        logScale,
      },
    });
  }

  #updateActiveDrag(active: ActiveDrag, event: PointerEvent): void {
    const bounds = this.#readStageBounds();
    const next = toStagePoint(event, bounds);
    if (active.kind === "pan") {
      this.#activeDrag = { kind: "pan", pointerId: active.pointerId, lastPoint: next };
      this.#accumulatePanDelta(next.x - active.lastPoint.x, next.y - active.lastPoint.y);
      return;
    }
    if (active.kind === "marquee") {
      const geometry = computeMarqueeGeometry(active.start, next, bounds.width, bounds.height);
      if (!geometry?.canCommit) {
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

  #accumulatePanDelta(rawDx: number, rawDy: number): void {
    if (this.#pending !== undefined && this.#pending.kind !== "pan") {
      this.#flush();
    }
    const scale = this.#viewport.getScale();
    const dx = rawDx * scale;
    const dy = rawDy * scale;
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

  #finishActiveDrag(event: PointerEvent, mode: "commit" | "cancel"): void {
    if (this.#activeDrag?.pointerId !== event.pointerId) return;
    if (this.#activeDrag.kind === "marquee") {
      if (mode === "commit") this.#commitMarquee(this.#activeDrag.start, event);
      else this.#cancelMarquee();
      return;
    }
    this.#flush();
    this.#activeDrag = undefined;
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
    if (this.#touch.isPinching) {
      const delta = this.#touch.consumePinchDelta();
      if (delta) {
        this.#emitPinchDelta(delta);
      }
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

  #emitPinchDelta(delta: PinchDelta): void {
    const scale = this.#viewport.getScale();
    const panDx = delta.panDx * scale;
    const panDy = delta.panDy * scale;
    const hasPan = panDx !== 0 || panDy !== 0;
    const hasZoom = delta.logScale !== 0;
    const hasRotation = delta.deltaRotation !== 0;
    this.#transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      ...(hasPan ? { pan: { dx: panDx, dy: panDy } } : {}),
      ...(hasZoom || hasRotation
        ? {
            anchored: {
              anchorX: delta.anchorX * scale,
              anchorY: delta.anchorY * scale,
              ...(hasZoom ? { logScale: delta.logScale } : {}),
              ...(hasRotation ? { deltaRotation: delta.deltaRotation } : {}),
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

  #isWheelBlocked(): boolean {
    return (
      (this.#activeDrag !== undefined && this.#activeDrag.kind !== "pan")
      || this.#touch.hasActiveTouches
    );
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
