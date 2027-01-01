import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  CLIENT_COLOR_SETTINGS,
  CLIENT_RESIZE,
  CLIENT_TRANSFORM_VIEW,
} from "../core_protocol/protocol_api.ts";
import { type ViewportPose } from "../core_protocol/transport_api.ts";
import { EMPTY_WORDS } from "./frame_decoder.ts";
import {
  DEFAULT_POSE,
  FakePresenterCanvas,
  PASS_1X_MASK,
  makeDecodedFrame,
  solidTile,
} from "./frame_presenter_test/testing/harness.ts";
import { PresentationPipeline } from "./presentation_pipeline.ts";

function createPipelineHarness(width: number, height: number) {
  const fractalCanvas = new FakePresenterCanvas(width, height);
  const overlayCanvas = new FakePresenterCanvas(width, height);
  const offscreenCanvases: FakePresenterCanvas[] = [];
  const acknowledged: number[] = [];

  const pipeline = new PresentationPipeline({
    fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
    overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
    pixelRatio: 1,
    onFramePainted: frameSeq => {
      acknowledged.push(frameSeq);
    },
    createOffscreenCanvas: (surfaceWidth, surfaceHeight) => {
      const surface = new FakePresenterCanvas(surfaceWidth, surfaceHeight);
      offscreenCanvases.push(surface);
      return surface as unknown as OffscreenCanvas;
    },
  });

  return { pipeline, fractalCanvas, overlayCanvas, offscreenCanvases, acknowledged };
}

void describe("PresentationPipeline", () => {
  void it("defers decoded frame authority and status ingestion to rAF so intervening resizes discard dropped frames cleanly", () => {
    const { pipeline, acknowledged } = createPipelineHarness(8, 8);

    const initialResize = pipeline.submitCommand({ type: CLIENT_RESIZE, width: 8, height: 8 });
    assert.equal(initialResize.envelopes.length, 1);

    // Queue an 8x8 frame before rAF, then resize to 12x12 before rAF ticks.
    pipeline.queueDecodedFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        acknowledgedSeq: 1,
        width: 8,
        height: 8,
        tiles: [solidTile(0, 0, 8, 8, 0xff11_2233)],
      }),
    );
    const resizeTo12 = pipeline.submitCommand({ type: CLIENT_RESIZE, width: 12, height: 12 });
    assert.equal(resizeTo12.envelopes.length, 1);
    assert.equal(resizeTo12.envelopes[0]?.seq, 2);

    // Flushing on rAF rejects the stale 8x8 frame without advancing commandGate or statusTracker,
    // while still releasing its FrameAck credit when paint() runs.
    const staleIngestion = pipeline.flushDecodedFrames();
    assert.deepEqual(staleIngestion, { applied: false, settled: false });
    pipeline.paint(16);
    assert.deepEqual(acknowledged, [1]);
    const statusAfterDrop = pipeline.nextStatusUpdate(true);
    assert.ok(statusAfterDrop?.progress.phase === "empty");
    assert.equal(statusAfterDrop.viewport, undefined);

    // Matching 12x12 settled frame for seq=2 commits cleanly and reports settled=true.
    pipeline.queueDecodedFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 2,
        acknowledgedSeq: 2,
        width: 12,
        height: 12,
        tiles: [solidTile(0, 0, 12, 12, 0xff44_5566)],
      }),
    );
    const settledIngestion = pipeline.flushDecodedFrames();
    assert.deepEqual(settledIngestion, { applied: true, settled: true });
    pipeline.paint(32);
    assert.deepEqual(acknowledged, [1, 2]);
    const settledStatus = pipeline.nextStatusUpdate(false);
    assert.ok(settledStatus?.progress.phase === "progress");
    assert.equal(settledStatus.progress.active, false);
    assert.equal(settledStatus.viewport?.width, 12);
  });

  void it("latches multi-envelope command sequences using commandGate.lastSeq and aligns strided Wasm ingestion", () => {
    const { pipeline, fractalCanvas, acknowledged } = createPipelineHarness(8, 8);
    const basePose: ViewportPose = { centerX: 0, centerY: 0, scaleInv: 1, rotation: 0 };

    // Consume an initial settled strided Wasm frame.
    const initial = pipeline.consumeStridedFrame(presenter => {
      const pixels = new Uint32Array(64).fill(0xffaa_bbcc);
      const applied = presenter.applyStridedFrame({
        frameSeq: 1,
        renderId: 1,
        acknowledgedSeq: 0,
        passIndex: 6,
        completedPasses: PASS_1X_MASK,
        enabledPasses: PASS_1X_MASK,
        viewportPose: basePose,
        surfaceEpoch: 1,
        panX: 0,
        panY: 0,
        width: 8,
        height: 8,
        pixels,
        pixelsWordOffset: 0,
        stridePixels: 8,
        tiles: new Uint32Array([0, 0, 8, 8]),
        tileCount: 1,
        workers: EMPTY_WORDS,
        splits: EMPTY_WORDS,
        completed: EMPTY_WORDS,
      });
      return applied
        ? {
            frameSeq: 1,
            renderId: 1,
            acknowledgedSeq: 0,
            passIndex: 6,
            completedPasses: PASS_1X_MASK,
            enabledPasses: PASS_1X_MASK,
            passProgress: [0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0],
            width: 8,
            height: 8,
            workerCount: 0,
            splitCount: 0,
            completedCount: 0,
            tileCount: 1,
            viewportPose: basePose,
            surfaceEpoch: 1,
            panX: 0,
            panY: 0,
          }
        : undefined;
    });
    assert.deepEqual(initial, { applied: true, settled: true });
    pipeline.paint(16);
    assert.deepEqual(acknowledged, [1]);

    // Buffer a transform, then submit an ordered appearance command so two envelopes emit together.
    const buffered = pipeline.submitCommand({
      type: CLIENT_TRANSFORM_VIEW,
      pan: { dx: 3, dy: -2 },
    });
    assert.equal(buffered.envelopes.length, 0);
    assert.equal(pipeline.hasPendingTransform, true);

    const ordered = pipeline.submitCommand({
      type: CLIENT_COLOR_SETTINGS,
      palette: [{ r: 255, g: 0, b: 0, steps: 16 }],
    });
    assert.equal(ordered.envelopes.length, 2);
    assert.equal(ordered.envelopes[0]?.seq, 1);
    assert.equal(ordered.envelopes[1]?.seq, 2);
    assert.equal(pipeline.hasPendingTransform, false);

    // A settled frame carrying only ackSeq=1 (before seq=2) must NOT report settled=true.
    pipeline.queueDecodedFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 2,
        acknowledgedSeq: 1,
        width: 8,
        height: 8,
        viewportPose: { ...DEFAULT_POSE, centerX: -3, centerY: -2, scaleInv: 1 },
        tiles: [solidTile(0, 0, 8, 8, 0xff22_3344)],
      }),
    );
    assert.deepEqual(pipeline.flushDecodedFrames(), { applied: true, settled: false });

    // Disconnect clears queued frames and resets commandGate without erasing cached status phase.
    pipeline.queueDecodedFrame(
      makeDecodedFrame({
        frameSeq: 3,
        renderId: 3,
        acknowledgedSeq: 2,
        width: 8,
        height: 8,
        tiles: [solidTile(0, 0, 8, 8, 0xff55_6677)],
      }),
    );
    pipeline.resetForDisconnect();
    assert.deepEqual(pipeline.flushDecodedFrames(), { applied: false, settled: false });
    assert.ok(fractalCanvas.context.drawCalls.length >= 1);
  });

  void it("prunes queued decoded frames across an A -> B -> A pre-rAF resize bounce and acknowledges the latest skipped frame", () => {
    const { pipeline, acknowledged } = createPipelineHarness(8, 8);

    pipeline.submitCommand({ type: CLIENT_RESIZE, width: 8, height: 8 });
    pipeline.queueDecodedFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 2,
        acknowledgedSeq: 1,
        width: 8,
        height: 8,
        completedPasses: 0,
        tiles: [solidTile(0, 0, 4, 4, 0xff11_2233)],
      }),
    );

    // Bounce 8x8 -> 12x12 -> 8x8 before rAF: queued frame 1 is pruned and acknowledged on paint().
    pipeline.submitCommand({ type: CLIENT_RESIZE, width: 12, height: 12 });
    pipeline.submitCommand({ type: CLIENT_RESIZE, width: 8, height: 8 });
    assert.deepEqual(pipeline.flushDecodedFrames(), { applied: false, settled: false });
    pipeline.paint(16);
    assert.deepEqual(acknowledged, [1]);
    assert.equal(pipeline.nextStatusUpdate(true)?.viewport, undefined);
  });

  void it("dispatches leading-edge zoom immediately from idle, skips superseded dead-epoch frames queued before rAF, and unlocks on pass-0 completion", () => {
    const { pipeline, acknowledged } = createPipelineHarness(128, 64);
    const defaultEnabled = (1 << 10) - 1;

    // Seed #base at 1x on DEFAULT_POSE.
    pipeline.queueDecodedFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        acknowledgedSeq: 0,
        width: 128,
        height: 64,
        surfaceEpoch: 1,
        completedPasses: PASS_1X_MASK,
        enabledPasses: defaultEnabled,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 128, 64, 0xff11_1111)],
      }),
    );
    pipeline.flushDecodedFrames();
    pipeline.paint(10);

    // Leading-edge zoom from idle dispatches immediately at t=20 without waiting for rAF.
    const firstSubmit = pipeline.submitCommand(
      {
        type: CLIENT_TRANSFORM_VIEW,
        anchored: { anchorX: 64, anchorY: 32, logScale: Math.log(2.5) },
      },
      20,
    );
    assert.equal(firstSubmit.envelopes.length, 1);
    const [firstEnvelope] = firstSubmit.envelopes;
    assert.ok(firstEnvelope);
    assert.equal(firstEnvelope.seq, 1);
    assert.equal(firstEnvelope.command.type, "2");

    // Follow-up zoom tick while seq=1 is in flight coalesces cleanly without emitting immediately.
    const secondSubmit = pipeline.submitCommand(
      {
        type: CLIENT_TRANSFORM_VIEW,
        anchored: { anchorX: 64, anchorY: 32, logScale: 0.3 },
      },
      24,
    );
    assert.equal(secondSubmit.envelopes.length, 0);
    assert.equal(pipeline.flushTransformForRaf(32), undefined);

    // Queue an obsolete surfaceEpoch=1 frame followed by the fresh surfaceEpoch=2 pass-0 frame
    // before rAF: flushDecodedFrames skips the dead-epoch frame, applies epoch=2, and unlocks.
    const zoom1Pose: ViewportPose = {
      ...DEFAULT_POSE,
      scaleInv: DEFAULT_POSE.scaleInv / 2.5,
    };
    pipeline.queueDecodedFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 1,
        acknowledgedSeq: 0,
        width: 128,
        height: 64,
        surfaceEpoch: 1,
        passIndex: 7,
        completedPasses: (1 << 8) - 1,
        enabledPasses: defaultEnabled,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 128, 64, 0xff11_2222)],
      }),
    );
    pipeline.queueDecodedFrame(
      makeDecodedFrame({
        frameSeq: 3,
        renderId: 2,
        acknowledgedSeq: 1,
        width: 128,
        height: 64,
        surfaceEpoch: 2,
        passIndex: 1,
        completedPasses: 1,
        enabledPasses: defaultEnabled,
        viewportPose: zoom1Pose,
        tiles: [
          {
            x: 0,
            y: 0,
            width: 128,
            height: 64,
            step: 64,
            pixels: new Uint32Array([0xff22_2222, 0xff22_2222]),
          },
        ],
      }),
    );
    pipeline.flushDecodedFrames();
    pipeline.paint(40);
    assert.deepEqual(acknowledged, [1, 3]);

    const secondZoom = pipeline.flushTransformForRaf(40);
    assert.equal(secondZoom?.seq, 2);
  });

  void it("preserves an exact identity draw transform between CLIENT_RESIZE (e.g. 2x HiDPI toggle) and the first resized frame", () => {
    const fractalCanvas = new FakePresenterCanvas(80, 60);
    const overlayCanvas = new FakePresenterCanvas(80, 60);
    const pipeline = new PresentationPipeline({
      fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
      overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
      pixelRatio: 1,
      onFramePainted: () => {},
      createOffscreenCanvas: (width, height) =>
        new FakePresenterCanvas(width, height) as unknown as OffscreenCanvas,
    });

    pipeline.queueDecodedFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        acknowledgedSeq: 0,
        width: 80,
        height: 60,
        surfaceEpoch: 1,
        passIndex: 6,
        completedPasses: PASS_1X_MASK,
        enabledPasses: PASS_1X_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 80, 60, 0xff11_1111)],
      }),
    );
    pipeline.flushDecodedFrames();
    pipeline.paint(16);

    // 2x High-DPI resize rescales #desiredPose.scaleInv to 160x120 backing pixels while the display
    // canvas stays deferred at 80x60: paint() must convert targetPose back to 80x60 units and draw
    // at identity [1, 0, 0, 1, 0, 0] with zero 2x zoom jump!
    pipeline.submitCommand({ type: CLIENT_RESIZE, width: 160, height: 120 }, 24);
    fractalCanvas.context.drawCalls.length = 0;
    pipeline.paint(32);
    assert.equal(fractalCanvas.width, 80);
    assert.equal(fractalCanvas.height, 60);
    assert.equal(fractalCanvas.context.drawCalls.length, 1);
    assert.deepEqual(fractalCanvas.context.drawCalls[0]?.transform, [1, 0, 0, 1, 0, 0]);

    // Disconnecting clears #targetPose so subsequent offline resizes stay at identity without
    // rescaling the stale pre-disconnect targetPose.
    pipeline.resetForDisconnect();
    pipeline.resizeFractal(240, 180);
    fractalCanvas.context.drawCalls.length = 0;
    pipeline.paint(48);
    assert.equal(fractalCanvas.context.drawCalls.length, 1);
    assert.deepEqual(fractalCanvas.context.drawCalls[0].transform, [1, 0, 0, 1, 0, 0]);
  });
});
