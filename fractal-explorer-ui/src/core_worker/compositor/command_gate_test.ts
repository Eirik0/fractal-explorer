import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  CLIENT_COLOR_SETTINGS,
  CLIENT_FRACTAL_SETTINGS,
  CLIENT_RENDER_SETTINGS,
  CLIENT_RESET_VIEW,
  CLIENT_RESIZE,
  CLIENT_SET_VIEW,
  CLIENT_TRANSFORM_VIEW,
  FRACTAL_JULIA,
  RENDER_STRATEGY_SCANLINE,
} from "../../core_protocol/protocol_api.ts";
import { type ViewportPose } from "../../core_protocol/transport_api.ts";
import { PASS0_PACING_ESCAPE_MS, WorkerCommandGate } from "./command_gate.ts";

const BASE_POSE: ViewportPose = { centerX: -0.5, centerY: 0, scaleInv: 0.005, rotation: 0 };
const BASE_SIZE = { width: 800, height: 600 };

void describe("WorkerCommandGate", () => {
  void it("dispatches leading-edge spatial commands immediately when idle and folds subsequent bursts into SetView", () => {
    const gate = new WorkerCommandGate();
    gate.recordAuthoritativeFrame(0, BASE_POSE, BASE_SIZE);

    // Leading-edge pan from idle dispatches immediately at t=10 when nowMs is provided.
    const first = gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 100, dy: 40 } }, 10);
    assert.deepEqual(first.envelopes, [
      { seq: 1, command: { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 100, dy: 40 } } },
    ]);
    assert.equal(gate.hasPendingTransform, false);

    // Follow-up zoom+rotate while seq=1 is in flight coalesces into #desiredPose without sending.
    const second = gate.enqueue(
      {
        type: CLIENT_TRANSFORM_VIEW,
        anchored: { anchorX: 500, anchorY: 300, logScale: 0.5, deltaRotation: 0.25 },
      },
      12,
    );
    assert.equal(second.envelopes.length, 0);
    assert.equal(gate.hasPendingTransform, true);
    assert.equal(gate.flushForRaf(16), undefined);

    // Completing seq=1 unlocks the coalesced SetView on the next rAF.
    gate.recordAuthoritativeFrame(1, BASE_POSE, BASE_SIZE);
    const flushed = gate.flushForRaf(24);
    assert.ok(flushed);
    assert.equal(flushed.seq, 2);
    assert.equal(flushed.command.type, CLIENT_SET_VIEW);
    assert.equal(gate.hasPendingTransform, false);

    // Authoritative settlement snaps #desiredPose to Rust's exact ViewportPose.
    const authoritative: ViewportPose = {
      centerX: flushed.command.centerX + 1e-12,
      centerY: flushed.command.centerY,
      scaleInv: flushed.command.span / Math.sqrt(BASE_SIZE.width * BASE_SIZE.height),
      rotation: flushed.command.rotation,
    };
    gate.recordAuthoritativeFrame(2, authoritative, BASE_SIZE);
    assert.deepEqual(gate.targetPose(), authoritative);
  });

  void it("paces continuous drags to 1 unacknowledged pass-0 render with a 60 ms escape cap", () => {
    const gate = new WorkerCommandGate();
    gate.recordAuthoritativeFrame(0, BASE_POSE, BASE_SIZE);

    // Pure integer pan flushes as exact CLIENT_TRANSFORM_VIEW (zero 1-ULP SetView drift).
    gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 20, dy: 0 } });
    const first = gate.flushForRaf(10);
    assert.deepEqual(first, {
      seq: 1,
      command: { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 20, dy: 0 } },
    });

    // While seq=1 is unacknowledged, further drags update #desiredPose immediately for 120 Hz
    // reprojection without cancelling the backend before t = 10 + 60 = 70 ms.
    gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 30, dy: 0 } }, 18);
    const midDragPose = gate.targetPose();
    assert.ok(midDragPose && midDragPose.centerX < BASE_POSE.centerX - 0.2);
    assert.equal(gate.flushForRaf(26), undefined);
    assert.equal(gate.flushForRaf(69), undefined);
    assert.equal(gate.hasPendingTransform, true);

    // Incomplete frame (pass0Completed=false, e.g. 1x-only render mid-pass) does NOT unlock pacing.
    gate.recordAuthoritativeFrame(
      1,
      { ...BASE_POSE, centerX: BASE_POSE.centerX - 0.1 },
      BASE_SIZE,
      { pass0Completed: false },
    );
    assert.equal(gate.flushForRaf(30), undefined);

    // Arriving pass-0 completion frame for seq=1 unlocks the next pure-pan flush immediately
    // without snapping #desiredPose backward to the old pose.
    gate.recordAuthoritativeFrame(
      1,
      { ...BASE_POSE, centerX: BASE_POSE.centerX - 0.1 },
      BASE_SIZE,
      { pass0Completed: true },
    );
    assert.deepEqual(gate.targetPose(), midDragPose);
    const second = gate.flushForRaf(32);
    assert.deepEqual(second, {
      seq: 2,
      command: { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 30, dy: 0 } },
    });

    // Escape cap fires when pass 0 exceeds PASS0_PACING_ESCAPE_MS (e.g. heavy 2M-iter render).
    gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 15, dy: 0 } }, 40);
    assert.equal(gate.flushForRaf(32 + PASS0_PACING_ESCAPE_MS - 1), undefined);
    const escaped = gate.flushForRaf(32 + PASS0_PACING_ESCAPE_MS);
    assert.deepEqual(escaped, {
      seq: 3,
      command: { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 15, dy: 0 } },
    });

    // Coalescing opposite pans (+10, -10) while paced cancels to zero net pan (no wire send).
    gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 10, dy: 0 } }, 95);
    gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: -10, dy: 0 } }, 96);
    assert.equal(gate.hasPendingTransform, false);
    gate.recordAuthoritativeFrame(3, gate.targetPose() ?? BASE_POSE, BASE_SIZE);
    assert.equal(gate.flushForRaf(120), undefined);
  });

  void it("stops emitting redundant SetView commands at the f64 ULP zoom floor and recovers on zoom-out", () => {
    const gate = new WorkerCommandGate();
    const size = { width: 1920, height: 1080 };
    gate.recordAuthoritativeFrame(
      0,
      { centerX: -0.75, centerY: 0.1, scaleInv: 1e-14, rotation: 0 },
      size,
    );

    for (let index = 0; index < 30; index += 1) {
      gate.enqueue({
        type: CLIENT_TRANSFORM_VIEW,
        anchored: { anchorX: 960, anchorY: 540, logScale: 0.5 },
      });
    }
    const atFloor = gate.flushForRaf(16);
    assert.ok(atFloor);
    gate.recordAuthoritativeFrame(atFloor.seq, gate.targetPose() ?? BASE_POSE, size);

    // Additional zoom-in past the f64 floor produces zero dirty state or redundant envelopes.
    const floorRetry = gate.enqueue(
      {
        type: CLIENT_TRANSFORM_VIEW,
        anchored: { anchorX: 960, anchorY: 540, logScale: 0.5 },
      },
      24,
    );
    assert.equal(floorRetry.envelopes.length, 0);
    assert.equal(gate.hasPendingTransform, false);
    assert.equal(gate.flushForRaf(32), undefined);

    // Zooming back out immediately unlocks and emits SetView.
    const recovered = gate.enqueue(
      {
        type: CLIENT_TRANSFORM_VIEW,
        anchored: { anchorX: 960, anchorY: 540, logScale: -0.5 },
      },
      48,
    );
    assert.equal(recovered.envelopes.length, 1);
    assert.equal(recovered.envelopes[0]?.command.type, CLIENT_SET_VIEW);
  });

  void it("separates geometry barriers from appearance transitions and forwards raw transforms pre-boot", () => {
    const gate = new WorkerCommandGate();

    // Before first frame arrives (#desiredPose === undefined), raw CLIENT_TRANSFORM_VIEW forwards verbatim.
    const preBoot = gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 4, dy: -2 } }, 4);
    assert.equal(preBoot.envelopes.length, 0);
    const rawFlushed = gate.flushForRaf(16);
    assert.deepEqual(rawFlushed, {
      seq: 1,
      command: { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 4, dy: -2 } },
    });

    gate.recordAuthoritativeFrame(1, BASE_POSE, BASE_SIZE);

    // Color/Render settings flush pending integer pan immediately with "appearance" transition.
    gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 10, dy: 0 } });
    const colorResult = gate.enqueue({
      type: CLIENT_COLOR_SETTINGS,
      palette: [{ r: 255, g: 0, b: 0, steps: 16 }],
    });
    assert.equal(colorResult.envelopes.length, 2);
    assert.deepEqual(colorResult.envelopes[0]?.command, {
      type: CLIENT_TRANSFORM_VIEW,
      pan: { dx: 10, dy: 0 },
    });
    assert.deepEqual(colorResult.contentTransition, { minSeq: 3, kind: "appearance" });

    // Stale pre-transition frame (ackSeq < lastSeq) must never snap #desiredPose backward.
    const pannedPose = gate.targetPose();
    gate.recordAuthoritativeFrame(1, BASE_POSE, BASE_SIZE);
    assert.deepEqual(gate.targetPose(), pannedPose);

    const renderResult = gate.enqueue({
      type: CLIENT_RENDER_SETTINGS,
      maxIterations: 2_000,
      strategy: RENDER_STRATEGY_SCANLINE,
      passMask: 64,
    });
    assert.deepEqual(renderResult.contentTransition, { minSeq: 4, kind: "appearance" });

    // Resize updates #desiredPose/#desiredSize cleanly without geometry transition.
    const resizeResult = gate.enqueue({ type: CLIENT_RESIZE, width: 1600, height: 1200 });
    assert.equal(resizeResult.contentTransition, undefined);
    assert.ok(Math.abs((gate.targetPose()?.scaleInv ?? 0) - 0.0025) < 1e-12);

    // ResetView, Preset SetView, and FractalSettings create geometry barriers holding #desiredPose undefined.
    const resetResult = gate.enqueue({ type: CLIENT_RESET_VIEW });
    assert.deepEqual(resetResult.contentTransition, { minSeq: 6, kind: "geometry" });
    assert.equal(gate.targetPose(), undefined);

    // Pre-barrier frames do not clear the barrier; a pan queued while the barrier is active folds
    // into `#desiredPose` upon barrier release and stays paced on `flushForRaf`.
    gate.recordAuthoritativeFrame(5, BASE_POSE, BASE_SIZE);
    assert.equal(gate.targetPose(), undefined);
    gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 12, dy: -4 } }, 50);
    assert.equal(gate.hasPendingTransform, true);
    gate.recordAuthoritativeFrame(6, BASE_POSE, BASE_SIZE);
    assert.deepEqual(gate.targetPose(), {
      ...BASE_POSE,
      centerX: BASE_POSE.centerX - 12 * BASE_POSE.scaleInv,
      centerY: BASE_POSE.centerY - 4 * BASE_POSE.scaleInv,
    });
    assert.deepEqual(gate.flushForRaf(60), {
      seq: 7,
      command: { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 12, dy: -4 } },
    });
    // Subsequent transform while seq=7 is paced does not revert the folded pan.
    gate.enqueue({ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 4, dy: 0 } }, 65);
    assert.equal(gate.flushForRaf(70), undefined);
    assert.deepEqual(gate.flushForRaf(125), {
      seq: 8,
      command: { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 4, dy: 0 } },
    });

    const fractalResult = gate.enqueue({
      type: CLIENT_FRACTAL_SETTINGS,
      fractal: { fractal: FRACTAL_JULIA, cx: -0.4, cy: 0.6 },
    });
    assert.deepEqual(fractalResult.contentTransition, { minSeq: 9, kind: "geometry" });
    assert.equal(gate.targetPose(), undefined);

    gate.resetSession();
    assert.equal(gate.lastSeq, 0);
    assert.equal(gate.targetPose(), undefined);
  });
});
