import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { NO_CURSOR_COORD } from "../frame_api.ts";
import {
  MAX_TRAIL_SAMPLES,
  type OverlayRecordFlags,
  OverlayState,
  type ReadonlyWorkerTrailRing,
  computeFade,
} from "./state.ts";

const RECORD_ALL: OverlayRecordFlags = { trails: true, splits: true, completions: true };
const RECORD_NONE: OverlayRecordFlags = { trails: false, splits: false, completions: false };
const RECORD_TRAILS_ONLY: OverlayRecordFlags = { trails: true, splits: false, completions: false };

interface TrailPoint {
  readonly x: number;
  readonly y: number;
  readonly packed: number;
  readonly timestamp: number;
  readonly breakBefore: boolean;
}

function readRing(ring: ReadonlyWorkerTrailRing): TrailPoint[] {
  const out: TrailPoint[] = [];
  for (let offset = 0; offset < ring.length; offset += 1) {
    const index = (ring.head + offset) % MAX_TRAIL_SAMPLES;
    out.push({
      x: ring.x[index] ?? 0,
      y: ring.y[index] ?? 0,
      packed: ring.packed[index] ?? 0,
      timestamp: ring.timestamps[index] ?? 0,
      breakBefore: ring.breakBefore[index] === 1,
    });
  }
  return out;
}

void describe("OverlayState", () => {
  void it("gates trail, split, and completion retention on record flags without Canvas mocks", () => {
    const state = new OverlayState();
    const empty = new Uint32Array(0);
    const rectBatch = new Uint32Array([0, 0, 0, 50, 50]);

    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 10, 10, 0, 0, 100, 100]),
        splits: rectBatch,
        completed: rectBatch,
      },
      100,
      550,
      RECORD_NONE,
    );
    assert.equal(state.hasAnyCursor, true);
    assert.equal(state.trails.size, 0);
    assert.equal(state.hasDrawableTrails, false);
    assert.equal(state.splitBatches.length, 0);
    assert.equal(state.completionBatches.length, 0);

    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, NO_CURSOR_COORD, NO_CURSOR_COORD, 0, 0, 100, 100]),
        splits: rectBatch,
        completed: empty,
      },
      120,
      550,
      RECORD_ALL,
    );
    assert.equal(state.hasAnyCursor, false);
    assert.equal(state.trails.size, 0);
    assert.equal(state.splitBatches.length, 1);
    assert.equal(state.completionBatches.length, 0);
    state.clearSplits();
    assert.equal(state.splitBatches.length, 0);
  });

  void it("records per-sample packed passes, breaks on wraps/splits/steals, and pools TypedArrays in place", () => {
    const state = new OverlayState();
    const empty = new Uint32Array(0);
    const pass0 = (0 << 16) | 2;
    const pass1 = (1 << 16) | 2;

    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass0, 7, 10, 10, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      100,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    const initialRing = state.trails.get(2);
    assert.ok(initialRing);
    const pooledX = initialRing.x;
    const pooledPacked = initialRing.packed;
    assert.equal(state.hasDrawableTrails, false);

    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass0, 7, 20, 10, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      120,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    assert.equal(state.hasDrawableTrails, true);

    // Scanline wrap to (2, 11) sets breakBefore = true, then continuous move to (8, 11) attaches it.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass0, 7, 2, 11, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      140,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass0, 7, 8, 11, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      150,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    // Pass transition preserves pass0 on earlier samples and tags new sample with pass1 + break.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 7, 0, 0, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      160,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    // Split shrinks bounds to [0..50): previous sample (70, 5) lies outside -> breakBefore = true.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 7, 70, 5, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      180,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 7, 10, 5, 0, 0, 50, 100]),
        splits: empty,
        completed: empty,
      },
      200,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    // Consecutive break on task_id switch overwrites the unattached tail anchor (10, 5) in place
    // instead of stranding dead breakBefore = 1 entries, and stalling refreshes that anchor's clock.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 8, 90, 90, 50, 50, 50, 50]),
        splits: empty,
        completed: empty,
      },
      220,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 8, 90, 90, 50, 50, 50, 50]),
        splits: empty,
        completed: empty,
      },
      260,
      1_000,
      RECORD_TRAILS_ONLY,
    );

    const ring = state.trails.get(2);
    assert.ok(ring);
    assert.equal(ring.x, pooledX);
    assert.equal(ring.packed, pooledPacked);
    assert.deepEqual(readRing(ring), [
      { x: 10, y: 10, packed: pass0, timestamp: 100, breakBefore: false },
      { x: 20, y: 10, packed: pass0, timestamp: 120, breakBefore: false },
      { x: 2, y: 11, packed: pass0, timestamp: 140, breakBefore: true },
      { x: 8, y: 11, packed: pass0, timestamp: 150, breakBefore: false },
      { x: 0, y: 0, packed: pass1, timestamp: 160, breakBefore: true },
      { x: 70, y: 5, packed: pass1, timestamp: 180, breakBefore: false },
      { x: 90, y: 90, packed: pass1, timestamp: 260, breakBefore: true },
    ]);

    // After earlier segments expire at t = 1180 (180 + 1000), the refreshed tail anchor (90,90)@260
    // survives with breakBefore reset to false and hasDrawableTrails = false until t = 1260.
    state.prune(1_180, 1_000);
    const prunedRing = state.trails.get(2);
    assert.ok(prunedRing);
    assert.equal(state.hasDrawableTrails, false);
    assert.deepEqual(readRing(prunedRing), [
      { x: 90, y: 90, packed: pass1, timestamp: 260, breakBefore: false },
    ]);

    // Clearing fades on a pan/zoom renderId step returns rings to the internal pool and reuses
    // the exact same TypedArrays on the next telemetry sample.
    state.update(
      {
        renderId: 2,
        workers: new Uint32Array([pass0, 9, 5, 5, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      240,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    const reusedRing = state.trails.get(2);
    assert.ok(reusedRing);
    assert.equal(reusedRing.x, pooledX);
    assert.equal(reusedRing.packed, pooledPacked);
    assert.equal(reusedRing.length, 1);
    assert.equal(state.hasDrawableTrails, false);
  });

  void it("decays stationary cursors and slow-step segments smoothly without mid-fade pops", () => {
    const state = new OverlayState();
    const empty = new Uint32Array(0);

    // 1-sample stationary anchor refreshes its timestamp without becoming drawable.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 10, 10, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      100,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 10, 10, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      400,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    assert.equal(state.trails.get(0)?.timestamps[0], 400);
    assert.equal(state.hasDrawableTrails, false);

    // Slow step from (10,10)@400 to (20,10)@1200 (dt = 800 ms < 1000 ms).
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 20, 10, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      1_200,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    assert.equal(state.hasDrawableTrails, true);

    // Subsequent stationary dwell at (20,10) must NOT refresh timestamps[tail], and pruning at
    // t = 1500 (past head 400 + 1000, before tail 1200 + 1000) must keep the fading segment alive.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 20, 10, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      1_500,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    const ring = state.trails.get(0);
    assert.ok(ring);
    assert.deepEqual(readRing(ring), [
      { x: 10, y: 10, packed: 0, timestamp: 400, breakBefore: false },
      { x: 20, y: 10, packed: 0, timestamp: 1_200, breakBefore: false },
    ]);
    assert.equal(state.hasDrawableTrails, true);

    // At t = 2200 (tail 1200 + 1000), the segment finishes fading and the ring returns to pool.
    state.prune(2_200, 1_000);
    assert.equal(state.hasDrawableTrails, false);
    assert.equal(state.trails.size, 0);
  });

  void it("prunes expired and unlinked heads accurately and wraps rings at MAX_TRAIL_SAMPLES", () => {
    const state = new OverlayState();
    const empty = new Uint32Array(0);
    for (let step = 0; step < MAX_TRAIL_SAMPLES + 10; step += 1) {
      state.update(
        {
          renderId: 1,
          workers: new Uint32Array([0, 1, step, 0, 0, 0, 200, 10]),
          splits: empty,
          completed: empty,
        },
        step * 10,
        1_000,
        RECORD_TRAILS_ONLY,
      );
    }
    const ring = state.trails.get(0);
    assert.ok(ring);
    const pooledY = ring.y;
    assert.equal(ring.length, MAX_TRAIL_SAMPLES);
    const points = readRing(ring);
    assert.equal(points[0]?.x, 10);
    assert.equal(points.at(-1)?.x, MAX_TRAIL_SAMPLES + 9);

    state.prune(1_500, 1_000);
    assert.ok((state.trails.get(0)?.length ?? 0) < MAX_TRAIL_SAMPLES);
    state.prune(2_000, 1_000);
    assert.equal(state.trails.size, 0);
    assert.equal(state.hasDrawableTrails, false);

    // Pool reuses buffers freed by pruneExpiredTrails too.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 1, 1, 0, 0, 200, 10]),
        splits: empty,
        completed: empty,
      },
      2_100,
      1_000,
      RECORD_TRAILS_ONLY,
    );
    assert.equal(state.trails.get(0)?.y, pooledY);

    assert.equal(computeFade(100, 100, 500), 1);
    assert.equal(computeFade(350, 100, 500), 0.25);
    assert.equal(computeFade(600, 100, 500), 0);
  });
});
