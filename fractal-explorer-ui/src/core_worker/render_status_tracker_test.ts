import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { type DecodedFrameHeader } from "./frame_decoder.ts";
import { WorkerRenderStatusTracker } from "./render_status_tracker.ts";
import { WORKER_RENDER_STATUS } from "./worker_api.ts";

function sampleHeader(overrides?: Partial<DecodedFrameHeader>): DecodedFrameHeader {
  return {
    frameSeq: 1,
    renderId: 1,
    acknowledgedSeq: 7,
    passIndex: 9,
    completedPasses: 0x3ff,
    enabledPasses: 0x3ff,
    passProgress: [255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0],
    width: 800,
    height: 600,
    workerCount: 0,
    splitCount: 0,
    completedCount: 0,
    tileCount: 0,
    viewportPose: { centerX: -0.6, centerY: 0, scaleInv: 0.005, rotation: 0.25 },
    surfaceEpoch: 1,
    panX: 0,
    panY: 0,
    ...overrides,
  };
}

void describe("WorkerRenderStatusTracker", () => {
  void it("streams live drag frames while resetting stale settled bars only until the first fresh frame lands", () => {
    const tracker = new WorkerRenderStatusTracker();
    assert.equal(tracker.nextUpdate(false, 0), undefined);

    const initial = tracker.nextUpdate(true, 7);
    assert.deepEqual(initial, {
      type: WORKER_RENDER_STATUS,
      progress: { phase: "empty", active: true },
    });
    assert.equal(tracker.nextUpdate(true, 7), undefined);
    // Subsequent in-flight boot commands must not advance awaitingMinSeq past 7.
    assert.equal(tracker.nextUpdate(true, 8), undefined);

    // Pre-command boot frame (ackSeq=0 while awaiting seq=7) stays in phase="restarting" while
    // retaining enabledPasses and viewport telemetry.
    tracker.recordHeader(sampleHeader({ acknowledgedSeq: 0 }));
    const staleBoot = tracker.nextUpdate(true, 8);
    assert.deepEqual(staleBoot, {
      type: WORKER_RENDER_STATUS,
      progress: { phase: "restarting", active: true, enabledPasses: 0x3ff },
      viewport: {
        pose: { centerX: -0.6, centerY: 0, scaleInv: 0.005, rotation: 0.25 },
        width: 800,
        height: 600,
      },
    });

    // Late superseded frames differing only in stale pass fields deduplicate during restart.
    tracker.recordHeader(
      sampleHeader({
        acknowledgedSeq: 0,
        passIndex: 4,
        completedPasses: 0b1111,
        passProgress: [255, 255, 255, 255, 64, 0, 0, 0, 0, 0, 0, 0, 0],
      }),
    );
    assert.equal(tracker.nextUpdate(true, 8), undefined);

    // Partial frame reaching seq=7 enters live progress even while seq=8 is already in flight.
    const partial = sampleHeader({
      acknowledgedSeq: 7,
      passIndex: 6,
      completedPasses: 0b11_1111,
      passProgress: [255, 255, 255, 255, 255, 255, 128, 0, 0, 0, 0, 0, 0],
    });
    tracker.recordHeader(partial);
    const activeUpdate = tracker.nextUpdate(true, 8);
    assert.ok(activeUpdate?.progress.phase === "progress");
    assert.equal(activeUpdate.progress.active, true);
    assert.equal(activeUpdate.progress.passProgress[6], 128);
    assert.equal(tracker.nextUpdate(true, 8), undefined);

    // Continuous drag commands mid-render do not wipe live progress back to phase="restarting".
    assert.equal(tracker.nextUpdate(true, 8), undefined);
    tracker.recordHeader(sampleHeader({ acknowledgedSeq: 8 }));
    const settled = tracker.nextUpdate(false, 8);
    assert.ok(settled?.progress.phase === "progress");
    assert.equal(settled.progress.active, false);

    // Starting a drag from settled (idle -> active) latches awaitingMinSeq=9, resets stale
    // settled bars immediately, ignores stray ackSeq=8 frames, and switches to live progress as
    // soon as ackSeq=9 arrives even when seq=10 is already in flight.
    const dragStart = tracker.nextUpdate(true, 9);
    assert.ok(dragStart?.progress.phase === "restarting");
    assert.equal(dragStart.progress.active, true);
    assert.equal(dragStart.progress.enabledPasses, 0x3ff);
    assert.equal(tracker.nextUpdate(true, 10), undefined);

    tracker.recordHeader(sampleHeader({ acknowledgedSeq: 8 }));
    assert.equal(tracker.nextUpdate(true, 10), undefined);

    tracker.recordHeader(
      sampleHeader({
        acknowledgedSeq: 9,
        passIndex: 4,
        completedPasses: 0b1111,
        passProgress: [255, 255, 255, 255, 160, 0, 0, 0, 0, 0, 0, 0, 0],
      }),
    );
    const liveDrag = tracker.nextUpdate(true, 10);
    assert.ok(liveDrag?.progress.phase === "progress");
    assert.equal(liveDrag.progress.active, true);
    assert.equal(liveDrag.progress.passProgress[4], 160);

    // If a fresh frame for lastSubmittedSeq is already recorded before idle -> active nextUpdate
    // executes, #resolveRestarting must not latch awaitingMinSeq or pin phase="restarting".
    tracker.recordHeader(sampleHeader({ acknowledgedSeq: 10 }));
    const settledTen = tracker.nextUpdate(false, 10);
    assert.ok(settledTen?.progress.phase === "progress");
    assert.equal(settledTen.progress.active, false);
    tracker.recordHeader(
      sampleHeader({
        acknowledgedSeq: 11,
        passIndex: 6,
        completedPasses: 0b11_1111,
        passProgress: [255, 255, 255, 255, 255, 255, 96, 0, 0, 0, 0, 0, 0],
      }),
    );
    const immediateActive = tracker.nextUpdate(true, 11);
    assert.ok(immediateActive?.progress.phase === "progress");
    assert.equal(immediateActive.progress.active, true);
    assert.equal(immediateActive.progress.passProgress[6], 96);
  });

  void it("keeps restarting paused on disconnect and re-latches awaitingMinSeq on resume", () => {
    const tracker = new WorkerRenderStatusTracker();
    tracker.recordHeader(sampleHeader({ acknowledgedSeq: 10 }));
    const settledTen = tracker.nextUpdate(false, 10);
    assert.ok(settledTen?.progress.phase === "progress");
    assert.equal(settledTen.progress.active, false);

    // Going idle during restarting keeps restarting latched (paused at 0%) instead of resurrecting
    // the stale settled seq=10 header; resuming from paused restarting with seq=12 re-latches 12.
    const restartEleven = tracker.nextUpdate(true, 11);
    assert.deepEqual(restartEleven?.progress, {
      phase: "restarting",
      active: true,
      enabledPasses: 0x3ff,
    });
    const pausedRestart = tracker.nextUpdate(false, 11);
    assert.deepEqual(pausedRestart?.progress, {
      phase: "restarting",
      active: false,
      enabledPasses: 0x3ff,
    });
    assert.equal(tracker.nextUpdate(false, 11), undefined);

    const resumedRestart = tracker.nextUpdate(true, 12);
    assert.deepEqual(resumedRestart?.progress, {
      phase: "restarting",
      active: true,
      enabledPasses: 0x3ff,
    });
    tracker.recordHeader(sampleHeader({ acknowledgedSeq: 11 }));
    assert.equal(tracker.nextUpdate(true, 12), undefined);

    tracker.recordHeader(
      sampleHeader({
        acknowledgedSeq: 12,
        passIndex: 4,
        completedPasses: 0b1111,
        passProgress: [255, 255, 255, 255, 192, 0, 0, 0, 0, 0, 0, 0, 0],
      }),
    );
    const liveResumed = tracker.nextUpdate(true, 12);
    assert.ok(liveResumed?.progress.phase === "progress");
    assert.equal(liveResumed.progress.active, true);
    assert.equal(liveResumed.progress.passProgress[4], 192);
  });

  void it("handles u32 sequence wraparound and gates stale ackSeq=0 frames after reconnect seq=0 replays", () => {
    const tracker = new WorkerRenderStatusTracker();

    // u32 sequence wraparound (0xffff_ffff -> 1) clears restarting cleanly on wrap.
    tracker.recordHeader(sampleHeader({ acknowledgedSeq: 0xffff_fffe }));
    const settledWrap = tracker.nextUpdate(false, 0xffff_fffe);
    assert.ok(settledWrap?.progress.phase === "progress");
    assert.equal(settledWrap.progress.active, false);
    assert.equal(tracker.nextUpdate(true, 0xffff_ffff)?.progress.phase, "restarting");
    tracker.recordHeader(sampleHeader({ acknowledgedSeq: 1 }));
    assert.equal(tracker.nextUpdate(true, 1)?.progress.phase, "progress");

    tracker.clearHeader();
    const afterReconnect = tracker.nextUpdate(true, 0);
    assert.deepEqual(afterReconnect, {
      type: WORKER_RENDER_STATUS,
      progress: { phase: "empty", active: true },
    });

    // Reconnect seq 0 replay must not latch awaitingMinSeq = 0 and prevent a subsequent seq >= 1
    // command from gating stale ackSeq = 0 begin_session() cached frames.
    assert.equal(tracker.nextUpdate(true, 1), undefined);
    tracker.recordHeader(sampleHeader({ acknowledgedSeq: 0 }));
    const staleReconnectFrame = tracker.nextUpdate(true, 1);
    assert.ok(staleReconnectFrame?.progress.phase === "restarting");

    tracker.recordHeader(
      sampleHeader({
        acknowledgedSeq: 1,
        passIndex: 4,
        completedPasses: 0b1111,
        passProgress: [255, 255, 255, 255, 112, 0, 0, 0, 0, 0, 0, 0, 0],
      }),
    );
    const freshReconnectFrame = tracker.nextUpdate(true, 1);
    assert.ok(freshReconnectFrame?.progress.phase === "progress");
    assert.equal(freshReconnectFrame.progress.passProgress[4], 112);

    tracker.reset();
    assert.equal(tracker.nextUpdate(false, 0), undefined);
  });
});
