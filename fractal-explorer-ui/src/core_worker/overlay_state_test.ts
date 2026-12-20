import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { NO_CURSOR_COORD } from "./frame_api.ts";
import {
  MAX_TRAIL_SAMPLES,
  OverlayState,
  type WorkerTrailRing,
  computeFade,
} from "./overlay_state.ts";

interface TrailPoint {
  readonly x: number;
  readonly y: number;
  readonly timestamp: number;
  readonly breakBefore: boolean;
}

function readRing(ring: WorkerTrailRing): TrailPoint[] {
  const out: TrailPoint[] = [];
  for (let offset = 0; offset < ring.length; offset += 1) {
    const idx = (ring.head + offset) % MAX_TRAIL_SAMPLES;
    out.push({
      x: ring.x[idx] ?? 0,
      y: ring.y[idx] ?? 0,
      timestamp: ring.timestamps[idx] ?? 0,
      breakBefore: ring.breakBefore[idx] === 1,
    });
  }
  return out;
}

void describe("OverlayState", () => {
  void it("gates trail recording on recordTrails and tracks cursor presence without Canvas mocks", () => {
    const state = new OverlayState();
    const empty = new Uint32Array(0);

    // When recordTrails is false (default preset), zero trails are allocated or recorded.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 10, 10, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      100,
      550,
      false,
    );
    assert.equal(state.hasAnyCursor, true);
    assert.equal(state.trails.size, 0);

    // Workers with NO_CURSOR_COORD report hasAnyCursor = false.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, NO_CURSOR_COORD, NO_CURSOR_COORD, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      120,
      550,
      true,
    );
    assert.equal(state.hasAnyCursor, false);
    assert.equal(state.trails.size, 0);
  });

  void it("marks trail breaks on scanline wraps, pass-index transitions, split shrinks, and resets on task_id change", () => {
    const state = new OverlayState();
    const empty = new Uint32Array(0);
    const pass0 = (0 << 16) | 2;
    const pass1 = (1 << 16) | 2;

    // 1. Continuous step along row 10: (10,10) -> (20,10) (breakBefore = false)
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass0, 7, 10, 10, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      100,
      1_000,
      true,
    );
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass0, 7, 20, 10, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      120,
      1_000,
      true,
    );
    // 2. Scanline wrap to (2,11) (breakBefore = true)
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass0, 7, 2, 11, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      140,
      1_000,
      true,
    );
    // 3. Pass transition (pass0 -> pass1) jumping upward to (0,0) (breakBefore = true!)
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 7, 0, 0, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      160,
      1_000,
      true,
    );
    // 4. Advance into right half (70, 5), then split shrinks bounds to [0..50) while task_id stays 7,
    // jumping cursor back to (10, 5): previous sample (70, 5) lies outside [0..50) -> breakBefore = true!
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 7, 70, 5, 0, 0, 100, 100]),
        splits: empty,
        completed: empty,
      },
      180,
      1_000,
      true,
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
      true,
    );

    const ring = state.trails.get(2);
    assert.ok(ring);
    assert.deepEqual(readRing(ring), [
      { x: 10, y: 10, timestamp: 100, breakBefore: false },
      { x: 20, y: 10, timestamp: 120, breakBefore: false },
      { x: 2, y: 11, timestamp: 140, breakBefore: true },
      { x: 0, y: 0, timestamp: 160, breakBefore: true },
      { x: 70, y: 5, timestamp: 180, breakBefore: false },
      { x: 10, y: 5, timestamp: 200, breakBefore: true },
    ]);

    // 5. Changing task_id resets the ring cleanly to 1 sample.
    state.update(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 8, 90, 90, 50, 50, 50, 50]),
        splits: empty,
        completed: empty,
      },
      220,
      1_000,
      true,
    );
    const resetRing = state.trails.get(2);
    assert.ok(resetRing);
    assert.deepEqual(readRing(resetRing), [{ x: 90, y: 90, timestamp: 220, breakBefore: false }]);
  });

  void it("wraps ring buffers at MAX_TRAIL_SAMPLES without losing newest entries and prunes expired samples", () => {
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
        true,
      );
    }
    const ring = state.trails.get(0);
    assert.ok(ring);
    assert.equal(ring.length, MAX_TRAIL_SAMPLES);
    const points = readRing(ring);
    assert.equal(points[0]?.x, 10);
    assert.equal(points.at(-1)?.x, MAX_TRAIL_SAMPLES + 9);

    // Prune expires old leading entries cleanly and removes the ring when empty.
    state.prune(1_500, 1_000);
    assert.ok((state.trails.get(0)?.length ?? 0) < MAX_TRAIL_SAMPLES);
    state.prune(2_000, 1_000);
    assert.equal(state.trails.size, 0);

    assert.equal(computeFade(100, 100, 500), 1);
    assert.equal(computeFade(350, 100, 500), 0.25);
    assert.equal(computeFade(600, 100, 500), 0);
  });
});
