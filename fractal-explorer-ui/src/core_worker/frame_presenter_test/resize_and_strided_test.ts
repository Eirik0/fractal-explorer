import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { EMPTY_WORDS } from "../frame_decoder.ts";
import {
  DEFAULT_ENABLED_MASK,
  DEFAULT_POSE,
  PASS_1X_MASK,
  createPresenterHarness,
  makeDecodedFrame,
  solidTile,
} from "./testing/harness.ts";

void describe("FramePresenter resize, strided tiles, and overlays", () => {
  void it("defers display canvas resize until a matching frame lands and acknowledges stale-size frames", () => {
    const { presenter, fractalCanvas, acknowledged } = createPresenterHarness(8, 8);

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        width: 8,
        height: 8,
        tiles: [solidTile(0, 0, 8, 8, 0xff11_2233)],
      }),
    );
    presenter.paint(16);
    assert.equal(fractalCanvas.width, 8);
    assert.deepEqual(acknowledged, [1]);

    assert.equal(presenter.resizeFractal(16, 12), true);
    // Display canvas keeps prior 8x8 bitmap until first 16x12 frame arrives.
    presenter.paint(24);
    assert.equal(fractalCanvas.width, 8);

    // Stale 8x8 frame is rejected yet still acknowledged so FrameAckGate never deadlocks.
    const acceptedStale = presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 1,
        width: 8,
        height: 8,
        tiles: [solidTile(0, 0, 8, 8, 0xff22_3344)],
      }),
    );
    assert.equal(acceptedStale, false);
    presenter.paint(32);
    assert.deepEqual(acknowledged, [1, 2]);
    assert.equal(fractalCanvas.width, 8);

    // Matching 16x12 frame promotes on pass-0 completion and resizes display canvas cleanly.
    const acceptedFresh = presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 3,
        renderId: 2,
        acknowledgedSeq: 2,
        width: 16,
        height: 12,
        surfaceEpoch: 2,
        completedPasses: 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        tiles: [solidTile(0, 0, 16, 12, 0xff44_5566)],
      }),
    );
    assert.equal(acceptedFresh, true);
    presenter.paint(48);
    assert.equal(fractalCanvas.width, 16);
    assert.equal(fractalCanvas.height, 12);
    assert.deepEqual(acknowledged, [1, 2, 3]);
  });

  void it("blits strided SharedArrayBuffer tiles and rejects follow-up deltas of a discarded renderId", () => {
    const { presenter, fractalCanvas, acknowledged } = createPresenterHarness(8, 8);

    const pixels = new Uint32Array(64).fill(0xffaa_bbcc);
    const applied = presenter.applyStridedFrame({
      frameSeq: 1,
      renderId: 1,
      acknowledgedSeq: 1,
      passIndex: 6,
      completedPasses: PASS_1X_MASK,
      enabledPasses: PASS_1X_MASK,
      viewportPose: DEFAULT_POSE,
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
    assert.equal(applied, true);
    presenter.paint(16);
    assert.equal(fractalCanvas.context.drawCalls.length, 1);
    assert.deepEqual(acknowledged, [1]);

    // Acknowledging a skipped queued frame emits its ACK cleanly on the next paint().
    presenter.acknowledgeSkippedFrame(2);
    presenter.paint(32);
    assert.deepEqual(acknowledged, [1, 2]);
  });
});
