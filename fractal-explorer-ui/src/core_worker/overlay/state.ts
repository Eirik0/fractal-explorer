import { assert } from "../../core_protocol/assert.ts";
import { ACTIVE_WORKER_WORDS, NO_CURSOR_COORD } from "../frame_api.ts";
import { EMPTY_WORDS, type FrameTelemetry } from "../frame_decoder.ts";

export const MAX_TRAIL_SAMPLES = 48;
const SCANLINE_WRAP_THRESHOLD_PX = 4;

export interface OverlayBatch {
  readonly coords: Uint32Array;
  readonly createdAt: number;
}

export interface WorkerTrailRing {
  readonly x: Uint32Array;
  readonly y: Uint32Array;
  readonly timestamps: Float64Array;
  readonly breakBefore: Uint8Array;
  head: number;
  length: number;
  taskId: number;
  packed: number;
}

export class OverlayState {
  readonly #splitBatches: OverlayBatch[] = [];
  readonly #completionBatches: OverlayBatch[] = [];
  readonly #trails = new Map<number, WorkerTrailRing>();

  #workers: Uint32Array = EMPTY_WORDS;
  #lastRenderId = 0;
  #hasAnyCursor = false;

  public get workers(): Uint32Array {
    return this.#workers;
  }

  public get splitBatches(): readonly OverlayBatch[] {
    return this.#splitBatches;
  }

  public get completionBatches(): readonly OverlayBatch[] {
    return this.#completionBatches;
  }

  public get trails(): ReadonlyMap<number, WorkerTrailRing> {
    return this.#trails;
  }

  public get hasAnyCursor(): boolean {
    return this.#hasAnyCursor;
  }

  public clear(): void {
    this.#workers = EMPTY_WORDS;
    this.#hasAnyCursor = false;
    this.clearFades();
  }

  public update(
    telemetry: FrameTelemetry,
    now: number,
    fadeMs: number,
    recordTrails: boolean,
  ): void {
    if (telemetry.renderId !== this.#lastRenderId) {
      this.#lastRenderId = telemetry.renderId;
      this.clearFades();
    } else {
      this.prune(now, fadeMs);
    }

    this.#workers = telemetry.workers;
    this.#hasAnyCursor = detectAnyCursor(telemetry.workers);
    if (fadeMs === 0) {
      return;
    }
    if (recordTrails) {
      this.#recordTrails(telemetry.workers, now);
    }
    if (telemetry.splits.length > 0) {
      this.#splitBatches.push({ coords: telemetry.splits, createdAt: now });
    }
    if (telemetry.completed.length > 0) {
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
    pruneExpiredTrails(this.#trails, now, fadeMs);
  }

  public clearFades(): void {
    this.#splitBatches.length = 0;
    this.#completionBatches.length = 0;
    this.#trails.clear();
  }

  public clearTrails(): void {
    this.#trails.clear();
  }

  #recordTrails(workers: Uint32Array, now: number): void {
    for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
      const cursorX = readTelemetryWord(workers, i + 2);
      const cursorY = readTelemetryWord(workers, i + 3);
      if (cursorX === NO_CURSOR_COORD && cursorY === NO_CURSOR_COORD) {
        continue;
      }
      this.#appendWorkerSample(workers, i, cursorX, cursorY, now);
    }
  }

  #appendWorkerSample(
    workers: Uint32Array,
    base: number,
    cursorX: number,
    cursorY: number,
    now: number,
  ): void {
    const packed = readTelemetryWord(workers, base);
    const taskId = readTelemetryWord(workers, base + 1);
    const workerId = packed & 0xffff;
    const existing = this.#trails.get(workerId);
    if (!existing || existing.taskId !== taskId) {
      this.#trails.set(workerId, createTrailRing(packed, taskId, cursorX, cursorY, now));
      return;
    }

    const tailIndex = (existing.head + existing.length - 1) % MAX_TRAIL_SAMPLES;
    const lastX = readTelemetryWord(existing.x, tailIndex);
    const lastY = readTelemetryWord(existing.y, tailIndex);
    const passChanged = existing.packed !== packed;
    existing.packed = packed;

    if (!passChanged && lastX === cursorX && lastY === cursorY) {
      existing.timestamps[tailIndex] = now;
      return;
    }

    const outsideBounds = isOutsideWorkerBounds(workers, base, lastX, lastY);
    const isScanlineWrap = cursorY > lastY && lastX - cursorX > SCANLINE_WRAP_THRESHOLD_PX;
    const breakBefore = passChanged || outsideBounds || isScanlineWrap ? 1 : 0;

    pushTrailSample(existing, cursorX, cursorY, now, breakBefore);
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

export function readTelemetryWord(words: Uint32Array, index: number): number {
  const value = words[index];
  assert(value !== undefined, "Overlay telemetry buffer truncated");
  return value;
}

function isOutsideWorkerBounds(workers: Uint32Array, base: number, x: number, y: number): boolean {
  const boundsX = readTelemetryWord(workers, base + 4);
  const boundsY = readTelemetryWord(workers, base + 5);
  const boundsW = readTelemetryWord(workers, base + 6);
  const boundsH = readTelemetryWord(workers, base + 7);
  return x < boundsX || x >= boundsX + boundsW || y < boundsY || y >= boundsY + boundsH;
}

function createTrailRing(
  packed: number,
  taskId: number,
  x: number,
  y: number,
  now: number,
): WorkerTrailRing {
  const ring: WorkerTrailRing = {
    x: new Uint32Array(MAX_TRAIL_SAMPLES),
    y: new Uint32Array(MAX_TRAIL_SAMPLES),
    timestamps: new Float64Array(MAX_TRAIL_SAMPLES),
    breakBefore: new Uint8Array(MAX_TRAIL_SAMPLES),
    head: 0,
    length: 1,
    taskId,
    packed,
  };
  ring.x[0] = x;
  ring.y[0] = y;
  ring.timestamps[0] = now;
  ring.breakBefore[0] = 0;
  return ring;
}

function pushTrailSample(
  ring: WorkerTrailRing,
  x: number,
  y: number,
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
  ring.x[writeIndex] = x;
  ring.y[writeIndex] = y;
  ring.timestamps[writeIndex] = now;
  ring.breakBefore[writeIndex] = breakBefore;
}

function detectAnyCursor(workers: Uint32Array): boolean {
  for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
    if (workers[i + 2] !== NO_CURSOR_COORD || workers[i + 3] !== NO_CURSOR_COORD) {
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
  trails: Map<number, WorkerTrailRing>,
  now: number,
  fadeMs: number,
): void {
  for (const [workerId, ring] of trails) {
    while (ring.length > 0 && now - (ring.timestamps[ring.head] ?? now) >= fadeMs) {
      ring.head = (ring.head + 1) % MAX_TRAIL_SAMPLES;
      ring.length -= 1;
    }
    if (ring.length === 0) {
      trails.delete(workerId);
    }
  }
}
