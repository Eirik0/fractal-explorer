import { assert } from "../core_protocol/assert.ts";
import {
  type RenderProgressState,
  type ViewportPose,
  type ViewportTelemetry,
} from "../core_protocol/transport_api.ts";
import { type FrameStatusHeader } from "./frame_decoder.ts";
import { WORKER_RENDER_STATUS, type WorkerRenderStatus } from "./worker_api.ts";

export class WorkerRenderStatusTracker {
  #header: FrameStatusHeader | undefined = undefined;
  #lastReported: WorkerRenderStatus | undefined = undefined;
  #awaitingMinSeq: number | undefined = undefined;

  public reset(): void {
    this.#header = undefined;
    this.#lastReported = undefined;
    this.#awaitingMinSeq = undefined;
  }

  public clearHeader(): void {
    this.#header = undefined;
    this.#awaitingMinSeq = undefined;
  }

  public recordHeader(header: FrameStatusHeader): void {
    // Copy only lightweight scalar/array header fields so DecodedFrame.tiles views never pin
    // multi-megabyte WebSocket ArrayBuffers across idle periods.
    this.#header = {
      acknowledgedSeq: header.acknowledgedSeq,
      passIndex: header.passIndex,
      completedPasses: header.completedPasses,
      enabledPasses: header.enabledPasses,
      passProgress: header.passProgress,
      width: header.width,
      height: header.height,
      viewportPose: header.viewportPose,
    };
    if (
      this.#awaitingMinSeq !== undefined
      && hasReachedSeq(header.acknowledgedSeq, this.#awaitingMinSeq)
    ) {
      this.#awaitingMinSeq = undefined;
    }
  }

  public nextUpdate(active: boolean, lastSubmittedSeq: number): WorkerRenderStatus | undefined {
    if (this.#lastReported === undefined && !active && this.#header === undefined) {
      return undefined;
    }
    const restarting = this.#resolveRestarting(active, lastSubmittedSeq);
    const next = buildWorkerRenderStatus({ active, restarting }, this.#header);
    if (workerRenderStatusEqual(this.#lastReported, next)) {
      return undefined;
    }
    this.#lastReported = next;
    return next;
  }

  #resolveRestarting(active: boolean, lastSubmittedSeq: number): boolean {
    if (!active) {
      return this.#awaitingMinSeq !== undefined;
    }
    const wasIdle = this.#lastReported !== undefined && !this.#lastReported.progress.active;
    if (
      lastSubmittedSeq !== 0
      && (this.#header === undefined
        || (wasIdle && !hasReachedSeq(this.#header.acknowledgedSeq, lastSubmittedSeq)))
      && (this.#awaitingMinSeq === undefined || wasIdle)
    ) {
      // Latch the starting command sequence only for real commands (seq != 0) on boot or
      // idle -> active transitions when the cached header has not yet reached lastSubmittedSeq,
      // preventing reconnect seq 0 replays from blocking later seq >= 1 gating and continuous
      // drags from resetting live progress.
      this.#awaitingMinSeq = lastSubmittedSeq;
    }
    return this.#awaitingMinSeq !== undefined;
  }
}

function hasReachedSeq(acknowledgedSeq: number, minimumSeq: number): boolean {
  assert(minimumSeq !== 0, "hasReachedSeq requires a non-zero command sequence");
  if (acknowledgedSeq === 0) {
    return false;
  }
  return ((acknowledgedSeq - minimumSeq) | 0) >= 0;
}

function buildWorkerRenderStatus(
  flags: { readonly active: boolean; readonly restarting: boolean },
  header: FrameStatusHeader | undefined,
): WorkerRenderStatus {
  if (header === undefined) {
    return {
      type: WORKER_RENDER_STATUS,
      progress: { phase: "empty", active: flags.active },
    };
  }
  const viewport: ViewportTelemetry = {
    pose: header.viewportPose,
    width: header.width,
    height: header.height,
  };
  if (flags.restarting) {
    return {
      type: WORKER_RENDER_STATUS,
      progress: {
        phase: "restarting",
        active: flags.active,
        enabledPasses: header.enabledPasses,
      },
      viewport,
    };
  }
  return {
    type: WORKER_RENDER_STATUS,
    progress: {
      phase: "progress",
      active: flags.active,
      passIndex: header.passIndex,
      completedPasses: header.completedPasses,
      enabledPasses: header.enabledPasses,
      passProgress: header.passProgress,
    },
    viewport,
  };
}

function workerRenderStatusEqual(
  previous: WorkerRenderStatus | undefined,
  next: WorkerRenderStatus,
): boolean {
  if (previous === undefined) {
    return false;
  }
  return (
    renderProgressEqual(previous.progress, next.progress)
    && viewportTelemetryEqual(previous.viewport, next.viewport)
  );
}

function renderProgressEqual(left: RenderProgressState, right: RenderProgressState): boolean {
  if (left.phase !== right.phase || left.active !== right.active) {
    return false;
  }
  switch (left.phase) {
    case "empty": {
      return right.phase === "empty";
    }
    case "restarting": {
      return right.phase === "restarting" && left.enabledPasses === right.enabledPasses;
    }
    case "progress": {
      return (
        right.phase === "progress"
        && left.passIndex === right.passIndex
        && left.completedPasses === right.completedPasses
        && left.enabledPasses === right.enabledPasses
        && passProgressEqual(left.passProgress, right.passProgress)
      );
    }
  }
}

function passProgressEqual(left: readonly number[], right: readonly number[]): boolean {
  if (left.length !== right.length) {
    return false;
  }
  for (let index = 0; index < left.length; index += 1) {
    if (left[index] !== right[index]) {
      return false;
    }
  }
  return true;
}

function viewportTelemetryEqual(
  left: ViewportTelemetry | undefined,
  right: ViewportTelemetry | undefined,
): boolean {
  if (left === right) {
    return true;
  }
  if (left === undefined || right === undefined) {
    return false;
  }
  return (
    left.width === right.width
    && left.height === right.height
    && viewportPoseEqual(left.pose, right.pose)
  );
}

function viewportPoseEqual(left: ViewportPose, right: ViewportPose): boolean {
  return (
    Object.is(left.centerX, right.centerX)
    && Object.is(left.centerY, right.centerY)
    && Object.is(left.scaleInv, right.scaleInv)
    && Object.is(left.rotation, right.rotation)
  );
}
