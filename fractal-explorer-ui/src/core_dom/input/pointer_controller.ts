import { CLIENT_TRANSFORM_VIEW } from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { type Viewport } from "../viewport.ts";
import {
  type PinchDelta,
  type StagePoint,
  clampWheelFrameDelta,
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
  #lastPointerType: string | undefined = undefined;
  #panRemainderX = 0;
  #panRemainderY = 0;
  #wheelFrameLogScale = 0;
  #wheelResetRafId: number | undefined = undefined;
  #pinchChannel: MessageChannel | undefined = undefined;
  #pinchFlushScheduled = false;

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
    this.#cancelWheelBudgetReset();
    this.#closePinchChannel();
    this.#cancelMarquee();
    this.#marqueeOverlay.dispose();
    this.#touch.cancelAll();
    this.#activeDrag = undefined;
    this.#lastPointerType = undefined;
    this.#resetPanRemainder();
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
    this.#resetPanRemainder();
    const point = toStagePoint(event, this.#readStageBounds());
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
    this.#resetPanRemainder();
    const point = toStagePoint(event, this.#readStageBounds());
    this.#stage.setPointerCapture(event.pointerId);
    this.#touch.onTouchDown(event.pointerId, point, event.timeStamp);
  }

  #handlePointerMove(event: PointerEvent): void {
    if (this.#touch.hasPointer(event.pointerId)) {
      const next = toStagePoint(event, this.#readStageBounds());
      const intent = this.#touch.onTouchMove(event.pointerId, next);
      if (intent?.kind === "pan") {
        this.#emitPanDelta(intent.dx, intent.dy);
      } else if (intent?.kind === "pinch") {
        this.#schedulePinchFlush();
      }
      return;
    }
    if (this.#activeDrag?.pointerId === event.pointerId) {
      this.#updateActiveDrag(this.#activeDrag, event);
    }
  }

  #handlePointerUp(event: PointerEvent): void {
    if (this.#touch.hasPointer(event.pointerId)) {
      this.#flushPendingPinch();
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
      this.#flushPendingPinch();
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
    const rawLogScale = computeWheelZoomFactor(
      event.deltaY,
      event.deltaMode,
      pageHeight,
      event.ctrlKey,
    );
    const logScale = clampWheelFrameDelta(this.#wheelFrameLogScale, rawLogScale);
    if (logScale === 0) {
      return;
    }
    this.#wheelFrameLogScale += logScale;
    this.#scheduleWheelBudgetReset();
    this.#emitAnchoredZoom(toStagePoint(event, bounds), logScale);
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
    this.#emitAnchoredZoom(
      toStagePoint(event, this.#readStageBounds()),
      event.altKey ? -DOUBLE_CLICK_ZOOM_FACTOR : DOUBLE_CLICK_ZOOM_FACTOR,
    );
  }

  #updateActiveDrag(active: ActiveDrag, event: PointerEvent): void {
    const bounds = this.#readStageBounds();
    const next = toStagePoint(event, bounds);
    if (active.kind === "pan") {
      this.#activeDrag = { kind: "pan", pointerId: active.pointerId, lastPoint: next };
      this.#emitPanDelta(next.x - active.lastPoint.x, next.y - active.lastPoint.y);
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
    const scale = this.#viewport.getScale();
    this.#transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      anchored: {
        anchorX: bounds.width * 0.5 * scale,
        anchorY: bounds.height * 0.5 * scale,
        deltaRotation: delta,
      },
    });
  }

  #schedulePinchFlush(): void {
    if (this.#pinchFlushScheduled) {
      return;
    }
    this.#pinchFlushScheduled = true;
    const channel = this.#ensurePinchChannel();
    channel.port2.postMessage(undefined);
  }

  #ensurePinchChannel(): MessageChannel {
    if (this.#pinchChannel === undefined) {
      const channel = new MessageChannel();
      channel.port1.addEventListener(
        "message",
        () => {
          this.#flushPendingPinch();
        },
        { signal: this.#abort.signal },
      );
      channel.port1.start();
      this.#pinchChannel = channel;
    }
    return this.#pinchChannel;
  }

  #flushPendingPinch(): void {
    if (!this.#pinchFlushScheduled) {
      return;
    }
    this.#pinchFlushScheduled = false;
    const delta = this.#touch.consumePinchDelta();
    if (delta === undefined) {
      return;
    }
    if (delta.logScale === 0 && delta.deltaRotation === 0) {
      this.#emitPanDelta(delta.panDx, delta.panDy);
      return;
    }
    this.#resetPanRemainder();
    this.#emitPinchDelta(delta);
  }

  #closePinchChannel(): void {
    this.#pinchFlushScheduled = false;
    if (this.#pinchChannel !== undefined) {
      this.#pinchChannel.port1.close();
      this.#pinchChannel.port2.close();
      this.#pinchChannel = undefined;
    }
  }

  #emitPanDelta(rawDx: number, rawDy: number): void {
    const scale = this.#viewport.getScale();
    const totalX = rawDx * scale + this.#panRemainderX;
    const totalY = rawDy * scale + this.#panRemainderY;
    const dx = Math.trunc(totalX);
    const dy = Math.trunc(totalY);
    this.#panRemainderX = totalX - dx;
    this.#panRemainderY = totalY - dy;
    if (dx === 0 && dy === 0) {
      return;
    }
    this.#transport.sendClientMessage({
      type: CLIENT_TRANSFORM_VIEW,
      pan: { dx, dy },
    });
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
      anchored: {
        anchorX: delta.anchorX * scale,
        anchorY: delta.anchorY * scale,
        ...(hasZoom ? { logScale: delta.logScale } : {}),
        ...(hasRotation ? { deltaRotation: delta.deltaRotation } : {}),
      },
    });
  }

  #finishActiveDrag(event: PointerEvent, mode: "commit" | "cancel"): void {
    if (this.#activeDrag?.pointerId !== event.pointerId) return;
    this.#resetPanRemainder();
    if (this.#activeDrag.kind === "marquee") {
      if (mode === "commit") this.#commitMarquee(this.#activeDrag.start, event);
      else this.#cancelMarquee();
      return;
    }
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

  #scheduleWheelBudgetReset(): void {
    if (this.#wheelResetRafId !== undefined) {
      return;
    }
    this.#wheelResetRafId = globalThis.requestAnimationFrame(() => {
      this.#wheelResetRafId = undefined;
      this.#wheelFrameLogScale = 0;
    });
  }

  #cancelWheelBudgetReset(): void {
    if (this.#wheelResetRafId !== undefined) {
      globalThis.cancelAnimationFrame(this.#wheelResetRafId);
      this.#wheelResetRafId = undefined;
    }
    this.#wheelFrameLogScale = 0;
  }

  #isWheelBlocked(): boolean {
    return (
      (this.#activeDrag !== undefined && this.#activeDrag.kind !== "pan")
      || this.#touch.hasActiveTouches
    );
  }

  #resetPanRemainder(): void {
    this.#panRemainderX = 0;
    this.#panRemainderY = 0;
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
