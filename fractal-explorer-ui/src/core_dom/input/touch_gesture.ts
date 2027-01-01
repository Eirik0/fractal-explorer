import { assert } from "../../core_protocol/assert.ts";
import {
  MIN_PINCH_DISTANCE_PX,
  type PinchDelta,
  type PinchMetrics,
  type StagePoint,
  computePinchDelta,
  computePinchMetrics,
} from "./gesture_math.ts";

const TOUCH_PAN_SLOP_PX = 5;

const TAP_MAX_DURATION_MS = 250;
const DOUBLE_TAP_MAX_INTERVAL_MS = 300;
const DOUBLE_TAP_MAX_DISTANCE_PX = 32;

export type TouchMoveIntent =
  | { readonly kind: "pan"; readonly dx: number; readonly dy: number }
  | { readonly kind: "pinch" };

export interface TouchTapZoom {
  readonly anchor: StagePoint;
  readonly logScale: number;
}

interface TouchPointerState {
  readonly start: StagePoint;
  point: StagePoint;
}

interface CompletedTap {
  readonly point: StagePoint;
  readonly timestampMs: number;
}

type TouchPhase =
  | { readonly kind: "idle" }
  | {
      readonly kind: "pending";
      readonly startMs: number;
      maxTouches: 1 | 2;
      readonly liftedPoints: StagePoint[];
      disqualified: boolean;
    }
  | { readonly kind: "pan" }
  | { readonly kind: "pinch"; anchor: PinchMetrics };

export class TouchGestureController {
  readonly #touches = new Map<number, TouchPointerState>();

  #phase: TouchPhase = { kind: "idle" };
  #lastSingleTap: CompletedTap | undefined = undefined;

  public get hasActiveTouches(): boolean {
    return this.#touches.size > 0;
  }

  public hasPointer(pointerId: number): boolean {
    return this.#touches.has(pointerId);
  }

  public canAcceptPointer(pointerId: number): boolean {
    return !this.#touches.has(pointerId) && this.#touches.size < 2;
  }

  public onTouchDown(pointerId: number, point: StagePoint, nowMs: number): void {
    const slotAvailable = !this.#touches.has(pointerId) && this.#touches.size < 2;
    assert(slotAvailable, "Touch pointer slot must be available");
    this.#touches.set(pointerId, { start: point, point });

    if (this.#phase.kind === "idle") {
      this.#phase = {
        kind: "pending",
        startMs: nowMs,
        maxTouches: 1,
        liftedPoints: [],
        disqualified: false,
      };
      return;
    }

    this.#lastSingleTap = undefined;
    if (this.#phase.kind === "pending") {
      if (this.#phase.maxTouches === 1 && !this.#phase.disqualified) {
        this.#phase.maxTouches = 2;
        return;
      }
      this.#phase = { kind: "pinch", anchor: this.#readCurrentPinchMetrics() };
      return;
    }

    if (this.#phase.kind === "pan") {
      this.#phase = { kind: "pinch", anchor: this.#readCurrentPinchMetrics() };
    }
  }

  public onExtraTouchDown(): void {
    this.#lastSingleTap = undefined;
    if (this.#phase.kind === "pending") {
      this.#phase.disqualified = true;
    }
  }

  public onTouchMove(pointerId: number, point: StagePoint): TouchMoveIntent | undefined {
    const touch = this.#touches.get(pointerId);
    if (!touch) {
      return undefined;
    }
    const previous = touch.point;
    touch.point = point;

    switch (this.#phase.kind) {
      case "idle": {
        return undefined;
      }
      case "pending": {
        return this.#handlePendingMove(touch, point);
      }
      case "pan": {
        return { kind: "pan", dx: point.x - previous.x, dy: point.y - previous.y };
      }
      case "pinch": {
        return { kind: "pinch" };
      }
    }
  }

  public consumePinchDelta(): PinchDelta | undefined {
    if (this.#phase.kind !== "pinch") {
      return undefined;
    }
    const anchor = this.#phase.anchor;
    const current = this.#readCurrentPinchMetrics();
    // Preserve prior valid separation/angle when one finger crosses over the other mid-gesture
    // so pinch zoom and rotation stay continuous across < MIN_PINCH_DISTANCE_PX collapse frames.
    this.#phase.anchor =
      current.distance < MIN_PINCH_DISTANCE_PX && anchor.distance >= MIN_PINCH_DISTANCE_PX
        ? {
            midX: current.midX,
            midY: current.midY,
            distance: anchor.distance,
            angle: anchor.angle,
          }
        : current;
    return computePinchDelta(anchor, current);
  }

  public onTouchUp(pointerId: number, point: StagePoint, nowMs: number): TouchTapZoom | undefined {
    const touch = this.#touches.get(pointerId);
    if (!touch) {
      return undefined;
    }
    this.#touches.delete(pointerId);

    switch (this.#phase.kind) {
      case "idle": {
        return undefined;
      }
      case "pending": {
        return this.#handlePendingUp(this.#phase, touch, point, nowMs);
      }
      case "pan": {
        this.#phase = { kind: "idle" };
        return undefined;
      }
      case "pinch": {
        this.#phase = this.#touches.size === 1 ? { kind: "pan" } : { kind: "idle" };
        return undefined;
      }
    }
  }

  public onTouchCancel(pointerId: number): void {
    if (!this.#touches.delete(pointerId)) {
      return;
    }
    this.#lastSingleTap = undefined;
    if (this.#touches.size === 0) {
      this.#phase = { kind: "idle" };
      return;
    }
    if (this.#phase.kind === "pinch") {
      this.#phase = { kind: "pan" };
      return;
    }
    if (this.#phase.kind === "pending") {
      this.#phase.disqualified = true;
    }
  }

  public cancelAll(): void {
    this.#touches.clear();
    this.#phase = { kind: "idle" };
    this.#lastSingleTap = undefined;
  }

  #handlePendingMove(touch: TouchPointerState, point: StagePoint): TouchMoveIntent | undefined {
    if (distanceBetween(touch.start, point) <= TOUCH_PAN_SLOP_PX) {
      return undefined;
    }
    this.#lastSingleTap = undefined;
    if (this.#touches.size === 2) {
      this.#phase = {
        kind: "pinch",
        anchor: this.#readStartPinchMetrics(),
      };
      return { kind: "pinch" };
    }
    this.#phase = { kind: "pan" };
    return { kind: "pan", dx: point.x - touch.start.x, dy: point.y - touch.start.y };
  }

  #handlePendingUp(
    phase: Extract<TouchPhase, { readonly kind: "pending" }>,
    touch: TouchPointerState,
    point: StagePoint,
    nowMs: number,
  ): TouchTapZoom | undefined {
    if (distanceBetween(touch.start, point) > TOUCH_PAN_SLOP_PX) {
      phase.disqualified = true;
    }
    phase.liftedPoints.push(point);
    if (this.#touches.size > 0) {
      return undefined;
    }

    this.#phase = { kind: "idle" };
    const duration = nowMs - phase.startMs;
    const first = phase.liftedPoints[0];
    const second = phase.liftedPoints[1];
    if (phase.disqualified || duration < 0 || duration > TAP_MAX_DURATION_MS || !first) {
      this.#lastSingleTap = undefined;
      return undefined;
    }
    if (phase.maxTouches === 2 && second) {
      this.#lastSingleTap = undefined;
      return {
        anchor: { x: (first.x + second.x) * 0.5, y: (first.y + second.y) * 0.5 },
        logScale: -Math.LN2,
      };
    }
    return this.#matchDoubleTap(first, nowMs);
  }

  #matchDoubleTap(point: StagePoint, nowMs: number): TouchTapZoom | undefined {
    const previous = this.#lastSingleTap;
    if (
      previous
      && nowMs >= previous.timestampMs
      && nowMs - previous.timestampMs <= DOUBLE_TAP_MAX_INTERVAL_MS
      && distanceBetween(previous.point, point) <= DOUBLE_TAP_MAX_DISTANCE_PX
    ) {
      this.#lastSingleTap = undefined;
      return { anchor: point, logScale: Math.LN2 };
    }
    this.#lastSingleTap = { point, timestampMs: nowMs };
    return undefined;
  }

  #readCurrentPinchMetrics(): PinchMetrics {
    const iterator = this.#touches.values();
    const first = iterator.next().value;
    const second = iterator.next().value;
    assert(first && second, "Touch pinch metrics require two active touches");
    return computePinchMetrics(first.point, second.point);
  }

  #readStartPinchMetrics(): PinchMetrics {
    const iterator = this.#touches.values();
    const first = iterator.next().value;
    const second = iterator.next().value;
    assert(first && second, "Touch start pinch metrics require two active touches");
    return computePinchMetrics(first.start, second.start);
  }
}

function distanceBetween(first: StagePoint, second: StagePoint): number {
  return Math.hypot(second.x - first.x, second.y - first.y);
}
