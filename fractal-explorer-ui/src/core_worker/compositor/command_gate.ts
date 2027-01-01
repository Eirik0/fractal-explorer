import {
  CLIENT_COLOR_SETTINGS,
  CLIENT_FRACTAL_SETTINGS,
  CLIENT_RENDER_SETTINGS,
  CLIENT_RESET_VIEW,
  CLIENT_RESIZE,
  CLIENT_SET_VIEW,
  CLIENT_THREAD_SETTINGS,
  CLIENT_TRANSFORM_VIEW,
  type ClientColorSettings,
  type ClientEnvelope,
  type ClientFractalSettings,
  type ClientMessage,
  type ClientRenderSettings,
  type ClientResize,
  type ClientThreadSettings,
  type ClientTransformView,
} from "../../core_protocol/protocol_api.ts";
import { hasReachedSeq, nextClientSeq } from "../../core_protocol/render_transport.ts";
import { type ViewportPose } from "../../core_protocol/transport_api.ts";
import {
  type SurfaceSize,
  applyViewTransformToPose,
  arePosesEqual,
  poseToViewportView,
  resizeViewportPose,
} from "./viewport_pose.ts";

export const PASS0_PACING_ESCAPE_MS = 60;
const MAX_INTEGER_PAN_DELTA = 0x7fff_ffff;

export type ContentTransitionKind = "geometry" | "appearance";

export interface AuthoritativeFrameOptions {
  readonly pass0Completed?: boolean;
}

type OrderedClientMessage =
  | ClientResize
  | ClientFractalSettings
  | ClientRenderSettings
  | ClientColorSettings
  | ClientThreadSettings;

export interface ContentTransition {
  readonly minSeq: number;
  readonly kind: ContentTransitionKind;
}

type PendingPoseDelta =
  | { readonly kind: "pan"; readonly dx: number; readonly dy: number }
  | { readonly kind: "view" };

interface InFlightSpatial {
  readonly seq: number;
  readonly sentAtMs: number;
}

export interface CommandGateEnqueueResult {
  readonly envelopes: readonly ClientEnvelope[];
  readonly contentTransition: ContentTransition | undefined;
}

/**
 * Pure worker-side command sequencer and single-`#desiredPose` pacing gate shared by
 * `FractalClientSession` and `WebPresenterSession`: dispatches the leading-edge spatial transform
 * immediately from idle so fast `pass 0` frames land before the first `rAF`, folds subsequent
 * high-rate pure integer backing-pixel pan bursts into exact `CLIENT_TRANSFORM_VIEW` deltas
 * (preserving backend `SafeImage` pan-shift with zero `1 ULP` `SetView` scale drift), emits
 * `CLIENT_SET_VIEW` for zoom/rotate gestures, paces spatial bursts until pass-0 completion (with a
 * `60 ms` escape), and flushes immediately on non-spatial commands.
 */
export class WorkerCommandGate {
  #lastSeq = 0;
  #desiredPose: ViewportPose | undefined = undefined;
  #desiredSize: SurfaceSize | undefined = undefined;
  #pendingPose: PendingPoseDelta | undefined = undefined;
  #pendingRawTransform: ClientTransformView | undefined = undefined;
  #poseBarrierSeq: number | undefined = undefined;
  #inFlightSpatial: InFlightSpatial | undefined = undefined;

  public get lastSeq(): number {
    return this.#lastSeq;
  }

  public get hasPendingTransform(): boolean {
    return this.#pendingPose !== undefined || this.#pendingRawTransform !== undefined;
  }

  public targetPose(): ViewportPose | undefined {
    return this.#desiredPose;
  }

  public enqueue(command: ClientMessage, nowMs?: number): CommandGateEnqueueResult {
    switch (command.type) {
      case CLIENT_TRANSFORM_VIEW: {
        return this.#enqueueTransform(command, nowMs);
      }
      case CLIENT_RESET_VIEW:
      case CLIENT_SET_VIEW: {
        return this.#enqueueGeometryBarrier(command);
      }
      case CLIENT_RESIZE:
      case CLIENT_FRACTAL_SETTINGS:
      case CLIENT_RENDER_SETTINGS:
      case CLIENT_COLOR_SETTINGS:
      case CLIENT_THREAD_SETTINGS: {
        return this.#enqueueOrderedCommand(command);
      }
    }
  }

  public flushForRaf(now: number): ClientEnvelope | undefined {
    if (this.#pendingRawTransform !== undefined) {
      const pending = this.#pendingRawTransform;
      this.#pendingRawTransform = undefined;
      return this.#stampEnvelope(pending);
    }
    if (
      this.#pendingPose === undefined
      || this.#desiredPose === undefined
      || this.#desiredSize === undefined
    ) {
      return undefined;
    }
    if (this.#isSpatialPacingActive(now)) {
      return undefined;
    }
    return this.#flushDesiredPose(this.#desiredPose, this.#desiredSize, this.#pendingPose, now);
  }

  public recordAuthoritativeFrame(
    acknowledgedSeq: number,
    pose: ViewportPose,
    size: SurfaceSize,
    options?: AuthoritativeFrameOptions,
  ): void {
    if (this.#poseBarrierSeq !== undefined) {
      if (!hasReachedSeq(acknowledgedSeq, this.#poseBarrierSeq)) {
        return;
      }
      this.#poseBarrierSeq = undefined;
      this.#desiredPose = pose;
      this.#desiredSize = size;
      this.#pendingPose = undefined;
      this.#inFlightSpatial = undefined;
      this.#foldPendingRawTransform();
      return;
    }

    const wasUninitialized = this.#desiredPose === undefined;
    this.#acknowledgeInFlightSpatial(acknowledgedSeq, options?.pass0Completed !== false);
    if (wasUninitialized || this.#canSnapToAuthoritativePose(acknowledgedSeq)) {
      this.#desiredPose = pose;
      this.#desiredSize = size;
      if (wasUninitialized) {
        this.#foldPendingRawTransform();
      }
    }
  }

  public resetSession(): void {
    this.#lastSeq = 0;
    this.#desiredPose = undefined;
    this.#desiredSize = undefined;
    this.#pendingPose = undefined;
    this.#pendingRawTransform = undefined;
    this.#poseBarrierSeq = undefined;
    this.#inFlightSpatial = undefined;
  }

  #foldPendingRawTransform(): void {
    const raw = this.#pendingRawTransform;
    if (raw === undefined || this.#desiredPose === undefined || this.#desiredSize === undefined) {
      return;
    }
    this.#pendingRawTransform = undefined;
    const nextPose = applyViewTransformToPose(this.#desiredPose, this.#desiredSize, raw);
    if (arePosesEqual(nextPose, this.#desiredPose)) {
      return;
    }
    this.#desiredPose = nextPose;
    this.#accumulateTransformMode(raw);
  }

  #enqueueTransform(command: ClientTransformView, nowMs?: number): CommandGateEnqueueResult {
    if (this.#desiredPose === undefined || this.#desiredSize === undefined) {
      this.#pendingRawTransform = combineRawTransform(this.#pendingRawTransform, command);
      return { envelopes: [], contentTransition: undefined };
    }
    const nextPose = applyViewTransformToPose(this.#desiredPose, this.#desiredSize, command);
    if (arePosesEqual(nextPose, this.#desiredPose)) {
      return { envelopes: [], contentTransition: undefined };
    }
    const wasIdle = this.#inFlightSpatial === undefined && this.#pendingPose === undefined;
    this.#desiredPose = nextPose;
    this.#accumulateTransformMode(command);
    if (wasIdle && nowMs !== undefined && this.#pendingPose !== undefined) {
      const envelope = this.#flushDesiredPose(
        this.#desiredPose,
        this.#desiredSize,
        this.#pendingPose,
        nowMs,
      );
      return { envelopes: [envelope], contentTransition: undefined };
    }
    return { envelopes: [], contentTransition: undefined };
  }

  #accumulateTransformMode(command: ClientTransformView): void {
    const integerPan = extractPureIntegerPan(command);
    const existing = this.#pendingPose;
    if (existing === undefined) {
      this.#pendingPose =
        integerPan !== undefined
          ? { kind: "pan", dx: integerPan.dx, dy: integerPan.dy }
          : { kind: "view" };
      return;
    }

    if (existing.kind === "pan" && integerPan !== undefined) {
      const nextDx = existing.dx + integerPan.dx;
      const nextDy = existing.dy + integerPan.dy;
      if (Math.abs(nextDx) <= MAX_INTEGER_PAN_DELTA && Math.abs(nextDy) <= MAX_INTEGER_PAN_DELTA) {
        this.#pendingPose =
          nextDx === 0 && nextDy === 0 ? undefined : { kind: "pan", dx: nextDx, dy: nextDy };
        return;
      }
    }

    this.#pendingPose = { kind: "view" };
  }

  #enqueueGeometryBarrier(command: ClientMessage): CommandGateEnqueueResult {
    this.#desiredPose = undefined;
    this.#pendingPose = undefined;
    this.#pendingRawTransform = undefined;
    this.#inFlightSpatial = undefined;
    const envelope = this.#stampEnvelope(command);
    this.#poseBarrierSeq = envelope.seq;
    return {
      envelopes: [envelope],
      contentTransition: { minSeq: envelope.seq, kind: "geometry" },
    };
  }

  #enqueueOrderedCommand(command: OrderedClientMessage): CommandGateEnqueueResult {
    const envelopes: ClientEnvelope[] = [];
    const flushed = this.#flushPendingImmediate();
    if (flushed !== undefined) {
      envelopes.push(flushed);
    }
    const envelope = this.#stampEnvelope(command);
    envelopes.push(envelope);
    const contentTransition = this.#recordOrderedSideEffects(command, envelope.seq);
    return { envelopes, contentTransition };
  }

  #flushPendingImmediate(): ClientEnvelope | undefined {
    if (this.#pendingRawTransform !== undefined) {
      const pending = this.#pendingRawTransform;
      this.#pendingRawTransform = undefined;
      return this.#stampEnvelope(pending);
    }
    if (
      this.#pendingPose !== undefined
      && this.#desiredPose !== undefined
      && this.#desiredSize !== undefined
    ) {
      return this.#flushDesiredPose(
        this.#desiredPose,
        this.#desiredSize,
        this.#pendingPose,
        undefined,
      );
    }
    return undefined;
  }

  #flushDesiredPose(
    pose: ViewportPose,
    size: SurfaceSize,
    pending: PendingPoseDelta,
    sentAtMs: number | undefined,
  ): ClientEnvelope {
    this.#pendingPose = undefined;

    let command: ClientMessage;
    if (pending.kind === "pan") {
      command = { type: CLIENT_TRANSFORM_VIEW, pan: { dx: pending.dx, dy: pending.dy } };
    } else {
      const view = poseToViewportView(pose, size);
      command = {
        type: CLIENT_SET_VIEW,
        centerX: view.centerX,
        centerY: view.centerY,
        span: view.span,
        rotation: view.rotation,
      };
    }

    const envelope = this.#stampEnvelope(command);
    this.#inFlightSpatial = sentAtMs === undefined ? undefined : { seq: envelope.seq, sentAtMs };
    return envelope;
  }

  #isSpatialPacingActive(now: number): boolean {
    if (this.#inFlightSpatial === undefined) {
      return false;
    }
    return now - this.#inFlightSpatial.sentAtMs < PASS0_PACING_ESCAPE_MS;
  }

  #acknowledgeInFlightSpatial(acknowledgedSeq: number, pass0Completed: boolean): void {
    if (
      this.#inFlightSpatial === undefined
      || !hasReachedSeq(acknowledgedSeq, this.#inFlightSpatial.seq)
      || !pass0Completed
    ) {
      return;
    }
    this.#inFlightSpatial = undefined;
  }

  #canSnapToAuthoritativePose(acknowledgedSeq: number): boolean {
    return (
      this.#pendingPose === undefined
      && (this.#lastSeq === 0 || hasReachedSeq(acknowledgedSeq, this.#lastSeq))
      && this.#inFlightSpatial === undefined
    );
  }

  #recordOrderedSideEffects(
    command: OrderedClientMessage,
    seq: number,
  ): ContentTransition | undefined {
    switch (command.type) {
      case CLIENT_RESIZE: {
        const nextSize: SurfaceSize = { width: command.width, height: command.height };
        if (this.#desiredPose !== undefined && this.#desiredSize !== undefined) {
          this.#desiredPose = resizeViewportPose(this.#desiredPose, this.#desiredSize, nextSize);
        }
        this.#desiredSize = nextSize;
        this.#inFlightSpatial = undefined;
        return undefined;
      }
      case CLIENT_FRACTAL_SETTINGS: {
        this.#desiredPose = undefined;
        this.#pendingPose = undefined;
        this.#inFlightSpatial = undefined;
        this.#poseBarrierSeq = seq;
        return { minSeq: seq, kind: "geometry" };
      }
      case CLIENT_COLOR_SETTINGS:
      case CLIENT_RENDER_SETTINGS: {
        return { minSeq: seq, kind: "appearance" };
      }
      case CLIENT_THREAD_SETTINGS: {
        return undefined;
      }
    }
  }

  #stampEnvelope(command: ClientMessage): ClientEnvelope {
    this.#lastSeq = nextClientSeq(this.#lastSeq);
    return { seq: this.#lastSeq, command };
  }
}

function extractPureIntegerPan(
  command: ClientTransformView,
): { readonly dx: number; readonly dy: number } | undefined {
  if (!hasZeroAnchoredDelta(command.anchored)) {
    return undefined;
  }
  const pan = command.pan;
  if (pan === undefined || !isValidIntegerDelta(pan.dx) || !isValidIntegerDelta(pan.dy)) {
    return undefined;
  }
  if (pan.dx === 0 && pan.dy === 0) {
    return undefined;
  }
  return { dx: pan.dx, dy: pan.dy };
}

function hasZeroAnchoredDelta(anchored: ClientTransformView["anchored"]): boolean {
  if (anchored === undefined) {
    return true;
  }
  return (anchored.logScale ?? 0) === 0 && (anchored.deltaRotation ?? 0) === 0;
}

function isValidIntegerDelta(value: number): boolean {
  return Number.isInteger(value) && Math.abs(value) <= MAX_INTEGER_PAN_DELTA;
}

function combineRawTransform(
  previous: ClientTransformView | undefined,
  next: ClientTransformView,
): ClientTransformView {
  if (previous === undefined || previous.anchored !== undefined || next.anchored !== undefined) {
    return next;
  }
  const previousPan = previous.pan;
  const nextPan = next.pan;
  if (previousPan === undefined || nextPan === undefined) {
    return next;
  }
  return {
    type: CLIENT_TRANSFORM_VIEW,
    pan: { dx: previousPan.dx + nextPan.dx, dy: previousPan.dy + nextPan.dy },
  };
}
