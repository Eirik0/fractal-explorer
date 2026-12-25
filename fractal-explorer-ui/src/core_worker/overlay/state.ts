import { assert } from "../../core_protocol/assert.ts";
import { ACTIVE_WORKER_WORDS, NO_CURSOR_COORD } from "../frame_api.ts";
import {
  ACTIVE_WORKER_OFFSET,
  EMPTY_WORDS,
  type FrameTelemetry,
  readTelemetryWord,
  unpackWorkerId,
} from "../frame_decoder.ts";

export const MAX_TRAIL_SAMPLES = 48;
const SCANLINE_WRAP_THRESHOLD_PX = 4;

export interface OverlayBatch {
  readonly coords: Uint32Array;
  readonly createdAt: number;
}

export interface OverlayRecordFlags {
  readonly trails: boolean;
  readonly splits: boolean;
  readonly completions: boolean;
}

export interface ReadonlyWorkerTrailRing {
  readonly x: Uint32Array;
  readonly y: Uint32Array;
  readonly packed: Uint32Array;
  readonly timestamps: Float64Array;
  readonly breakBefore: Uint8Array;
  readonly head: number;
  readonly length: number;
}

interface MutableWorkerTrailRing {
  readonly x: Uint32Array;
  readonly y: Uint32Array;
  readonly packed: Uint32Array;
  readonly timestamps: Float64Array;
  readonly breakBefore: Uint8Array;
  head: number;
  length: number;
  taskId: number;
}

export class OverlayState {
  readonly #splitBatches: OverlayBatch[] = [];
  readonly #completionBatches: OverlayBatch[] = [];
  readonly #trails = new Map<number, MutableWorkerTrailRing>();
  readonly #trailPool: MutableWorkerTrailRing[] = [];

  #workers: Uint32Array = EMPTY_WORDS;
  #lastRenderId = 0;

  public get workers(): Uint32Array {
    return this.#workers;
  }

  public get splitBatches(): readonly OverlayBatch[] {
    return this.#splitBatches;
  }

  public get completionBatches(): readonly OverlayBatch[] {
    return this.#completionBatches;
  }

  public get trails(): ReadonlyMap<number, ReadonlyWorkerTrailRing> {
    return this.#trails;
  }

  public get hasAnyCursor(): boolean {
    return detectAnyCursor(this.#workers);
  }

  public get hasDrawableTrails(): boolean {
    // Invariant: consecutive breakBefore=1 tail anchors are collapsed in place and unlinked heads
    // are pruned immediately, so any active ring with length >= 2 has at least one drawable segment.
    for (const ring of this.#trails.values()) {
      if (ring.length >= 2) {
        return true;
      }
    }
    return false;
  }

  public clear(): void {
    this.#workers = EMPTY_WORDS;
    this.clearFades();
  }

  public update(
    telemetry: FrameTelemetry,
    now: number,
    fadeMs: number,
    record: OverlayRecordFlags,
  ): void {
    if (telemetry.renderId !== this.#lastRenderId) {
      this.#lastRenderId = telemetry.renderId;
      this.clearFades();
    } else {
      this.prune(now, fadeMs);
    }

    this.#workers = telemetry.workers;
    if (fadeMs === 0) {
      return;
    }
    if (record.trails) {
      this.#recordTrails(telemetry.workers, now);
    }
    if (record.splits && telemetry.splits.length > 0) {
      this.#splitBatches.push({ coords: telemetry.splits, createdAt: now });
    }
    if (record.completions && telemetry.completed.length > 0) {
      this.#completionBatches.push({ coords: telemetry.completed, createdAt: now });
    }
  }

  public prune(now: number, fadeMs: number): void {
    if (fadeMs === 0) {
      this.clearFades();
      return;
    }
    pruneExpiredBatches(this.#splitBatches, now, fadeMs);
    pruneExpiredBatches(this.#completionBatches, now, fadeMs);
    pruneExpiredTrails(this.#trails, this.#trailPool, now, fadeMs);
  }

  public clearFades(): void {
    this.clearSplits();
    this.clearCompletions();
    this.clearTrails();
  }

  public clearSplits(): void {
    this.#splitBatches.length = 0;
  }

  public clearCompletions(): void {
    this.#completionBatches.length = 0;
  }

  public clearTrails(): void {
    for (const ring of this.#trails.values()) {
      releaseTrailRing(ring, this.#trailPool);
    }
    this.#trails.clear();
  }

  #recordTrails(workers: Uint32Array, now: number): void {
    for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
      const cursorX = readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.cursorX);
      const cursorY = readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.cursorY);
      if (cursorX === NO_CURSOR_COORD && cursorY === NO_CURSOR_COORD) {
        continue;
      }
      this.#appendWorkerSample(workers, i, now);
    }
  }

  #appendWorkerSample(workers: Uint32Array, base: number, now: number): void {
    const packed = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.packed);
    const taskId = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.taskId);
    const workerId = unpackWorkerId(packed);
    const existing = this.#trails.get(workerId);
    if (!existing) {
      const ring = acquireTrailRing(this.#trailPool, taskId);
      pushTrailSample(ring, workers, base, now, 0);
      this.#trails.set(workerId, ring);
      return;
    }

    assert(existing.length > 0, "Active trail ring must contain at least one sample");
    if (existing.taskId !== taskId) {
      appendAfterTaskSwitch(existing, workers, base, taskId, now);
      return;
    }

    appendToSameTaskRing(existing, workers, base, now);
  }
}

export function computeFade(now: number, createdAt: number, fadeMs: number): number {
  assert(fadeMs > 0, "computeFade requires positive fadeDurationMs");
  const elapsed = Math.max(0, now - createdAt);
  if (elapsed >= fadeMs) {
    return 0;
  }
  const remaining = 1 - elapsed / fadeMs;
  return remaining * remaining;
}

function appendAfterTaskSwitch(
  ring: MutableWorkerTrailRing,
  workers: Uint32Array,
  base: number,
  taskId: number,
  now: number,
): void {
  ring.taskId = taskId;
  if (isTailUnattachedAnchor(ring)) {
    overwriteTailAnchor(ring, workers, base, now);
  } else {
    pushTrailSample(ring, workers, base, now, 1);
  }
}

function appendToSameTaskRing(
  ring: MutableWorkerTrailRing,
  workers: Uint32Array,
  base: number,
  now: number,
): void {
  const packed = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.packed);
  const cursorX = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.cursorX);
  const cursorY = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.cursorY);
  const tailIndex = tailSampleIndex(ring);
  const lastX = readTelemetryWord(ring.x, tailIndex);
  const lastY = readTelemetryWord(ring.y, tailIndex);
  const passChanged = readTelemetryWord(ring.packed, tailIndex) !== packed;

  if (!passChanged && lastX === cursorX && lastY === cursorY) {
    if (isTailUnattachedAnchor(ring)) {
      ring.timestamps[tailIndex] = now;
    }
    return;
  }

  const outsideBounds = isOutsideWorkerBounds(workers, base, lastX, lastY);
  const wrapped = isScanlineWrap(lastX, lastY, cursorX, cursorY);
  const breakBefore = passChanged || outsideBounds || wrapped ? 1 : 0;

  if (breakBefore === 1 && isTailUnattachedAnchor(ring)) {
    overwriteTailAnchor(ring, workers, base, now);
    return;
  }

  pushTrailSample(ring, workers, base, now, breakBefore);
}

function acquireTrailRing(pool: MutableWorkerTrailRing[], taskId: number): MutableWorkerTrailRing {
  const ring: MutableWorkerTrailRing = pool.pop() ?? {
    x: new Uint32Array(MAX_TRAIL_SAMPLES),
    y: new Uint32Array(MAX_TRAIL_SAMPLES),
    packed: new Uint32Array(MAX_TRAIL_SAMPLES),
    timestamps: new Float64Array(MAX_TRAIL_SAMPLES),
    breakBefore: new Uint8Array(MAX_TRAIL_SAMPLES),
    head: 0,
    length: 0,
    taskId,
  };
  ring.taskId = taskId;
  return ring;
}

function isOutsideWorkerBounds(workers: Uint32Array, base: number, x: number, y: number): boolean {
  const boundsX = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.boundsX);
  const boundsY = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.boundsY);
  const boundsWidth = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.boundsWidth);
  const boundsHeight = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.boundsHeight);
  return x < boundsX || x >= boundsX + boundsWidth || y < boundsY || y >= boundsY + boundsHeight;
}

function isScanlineWrap(lastX: number, lastY: number, cursorX: number, cursorY: number): boolean {
  return cursorY > lastY && lastX - cursorX > SCANLINE_WRAP_THRESHOLD_PX;
}

function isTailUnattachedAnchor(ring: ReadonlyWorkerTrailRing): boolean {
  if (ring.length === 1) {
    return true;
  }
  const tailBreak = ring.breakBefore[tailSampleIndex(ring)];
  assert(tailBreak !== undefined, "Trail break flag out of bounds");
  return tailBreak === 1;
}

function overwriteTailAnchor(
  ring: MutableWorkerTrailRing,
  workers: Uint32Array,
  base: number,
  now: number,
): void {
  const tailIndex = tailSampleIndex(ring);
  writeTrailSample(ring, tailIndex, workers, base, now);
  ring.breakBefore[tailIndex] = ring.length === 1 ? 0 : 1;
}

function tailSampleIndex(ring: ReadonlyWorkerTrailRing): number {
  return (ring.head + ring.length - 1) % MAX_TRAIL_SAMPLES;
}

function pushTrailSample(
  ring: MutableWorkerTrailRing,
  workers: Uint32Array,
  base: number,
  now: number,
  breakBefore: number,
): void {
  let writeIndex: number;
  if (ring.length < MAX_TRAIL_SAMPLES) {
    writeIndex = (ring.head + ring.length) % MAX_TRAIL_SAMPLES;
    ring.length += 1;
  } else {
    writeIndex = ring.head;
    ring.head = (ring.head + 1) % MAX_TRAIL_SAMPLES;
  }
  writeTrailSample(ring, writeIndex, workers, base, now);
  ring.breakBefore[writeIndex] = breakBefore;
}

function writeTrailSample(
  ring: MutableWorkerTrailRing,
  index: number,
  workers: Uint32Array,
  base: number,
  now: number,
): void {
  ring.x[index] = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.cursorX);
  ring.y[index] = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.cursorY);
  ring.packed[index] = readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.packed);
  ring.timestamps[index] = now;
}

function detectAnyCursor(workers: Uint32Array): boolean {
  for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
    if (
      readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.cursorX) !== NO_CURSOR_COORD
      || readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.cursorY) !== NO_CURSOR_COORD
    ) {
      return true;
    }
  }
  return false;
}

function pruneExpiredBatches(batches: OverlayBatch[], now: number, fadeMs: number): void {
  let writeIndex = 0;
  for (const batch of batches) {
    if (now - batch.createdAt < fadeMs) {
      batches[writeIndex] = batch;
      writeIndex += 1;
    }
  }
  batches.length = writeIndex;
}

function pruneExpiredTrails(
  trails: Map<number, MutableWorkerTrailRing>,
  pool: MutableWorkerTrailRing[],
  now: number,
  fadeMs: number,
): void {
  for (const [workerId, ring] of trails) {
    pruneSingleTrailRing(ring, now, fadeMs);
    if (ring.length === 0) {
      releaseTrailRing(ring, pool);
      trails.delete(workerId);
    }
  }
}

function pruneSingleTrailRing(ring: MutableWorkerTrailRing, now: number, fadeMs: number): void {
  while (ring.length > 0) {
    if (ring.length === 1) {
      const headTimestamp = ring.timestamps[ring.head];
      assert(headTimestamp !== undefined, "Trail head timestamp out of bounds");
      if (now - headTimestamp < fadeMs) {
        ring.breakBefore[ring.head] = 0;
        return;
      }
      ring.head = (ring.head + 1) % MAX_TRAIL_SAMPLES;
      ring.length -= 1;
      continue;
    }
    const nextIndex = (ring.head + 1) % MAX_TRAIL_SAMPLES;
    const nextBreak = ring.breakBefore[nextIndex];
    const nextTimestamp = ring.timestamps[nextIndex];
    assert(
      nextBreak !== undefined && nextTimestamp !== undefined,
      "Trail next sample out of bounds",
    );
    if (nextBreak === 0 && now - nextTimestamp < fadeMs) {
      return;
    }
    ring.head = nextIndex;
    ring.length -= 1;
  }
}

function releaseTrailRing(ring: MutableWorkerTrailRing, pool: MutableWorkerTrailRing[]): void {
  ring.head = 0;
  ring.length = 0;
  pool.push(ring);
}
