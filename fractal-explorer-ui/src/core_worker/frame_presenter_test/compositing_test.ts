import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { type ViewportPose } from "../../core_protocol/transport_api.ts";
import {
  DEFAULT_ENABLED_MASK,
  DEFAULT_POSE,
  PASS_1X_MASK,
  createPresenterHarness,
  makeDecodedFrame,
  solidTile,
} from "./testing/harness.ts";

void describe("FramePresenter dark-matte compositing and same-epoch pan lockstep", () => {
  void it("shifts #base in lockstep on same-surfaceEpoch pan without allocating #incoming and clears exposed matte margins immediately", () => {
    const { presenter, fractalCanvas, offscreenCanvases } = createPresenterHarness(64, 64);

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        width: 64,
        height: 64,
        surfaceEpoch: 1,
        panX: 0,
        panY: 0,
        completedPasses: PASS_1X_MASK,
        enabledPasses: DEFAULT_ENABLED_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 64, 64, 0xff11_2233)],
      }),
    );
    presenter.paint(16);
    assert.equal(offscreenCanvases.length, 1);
    const baseSurface = offscreenCanvases[0];
    assert.ok(baseSurface);

    // Live 0 ms pan target pose BEFORE backend responds clears exposed margin to dark matte and
    // draws shifted #base cleanly in 1 nearest-neighbor draw call.
    const pannedPose: ViewportPose = {
      ...DEFAULT_POSE,
      centerX: DEFAULT_POSE.centerX - 10 * DEFAULT_POSE.scaleInv,
    };
    assert.equal(presenter.setTargetPose(pannedPose), true);
    fractalCanvas.context.drawCalls.length = 0;
    fractalCanvas.context.clearCalls = 0;
    presenter.paint(24);
    assert.equal(fractalCanvas.context.clearCalls, 1);
    assert.equal(fractalCanvas.context.drawCalls.length, 1);
    const [panDraw] = fractalCanvas.context.drawCalls;
    assert.ok(panDraw);
    assert.equal(panDraw.source, baseSurface);
    assert.equal(panDraw.smoothing, false);
    assert.equal(panDraw.transform[4], 10);

    // Same surfaceEpoch pan frame shifts #base in place (zero #incoming surface allocated!).
    baseSurface.context.drawCalls.length = 0;
    baseSurface.context.clearCalls = 0;
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 2,
        acknowledgedSeq: 2,
        width: 64,
        height: 64,
        surfaceEpoch: 1,
        panX: 10,
        panY: 0,
        completedPasses: PASS_1X_MASK,
        enabledPasses: DEFAULT_ENABLED_MASK,
        viewportPose: pannedPose,
        tiles: [solidTile(0, 0, 10, 64, 0xff44_5566)],
      }),
    );
    assert.equal(offscreenCanvases.length, 1);
    assert.equal(baseSurface.context.drawCalls.length, 1);
    assert.equal(baseSurface.context.drawCalls[0]?.compositeOp, "copy");
    assert.equal(baseSurface.context.globalCompositeOperation, "source-over");
    assert.equal(baseSurface.context.clearCalls, 0);

    fractalCanvas.context.drawCalls.length = 0;
    fractalCanvas.context.clearCalls = 0;
    presenter.paint(32);
    // Once backend catches up to targetPose, compositing reduces to 1 identity draw without clear.
    assert.equal(fractalCanvas.context.clearCalls, 0);
    assert.equal(fractalCanvas.context.drawCalls.length, 1);
    const [settledDraw] = fractalCanvas.context.drawCalls;
    assert.ok(settledDraw);
    assert.deepEqual(settledDraw.transform, [1, 0, 0, 1, 0, 0]);
  });

  void it("preserves #incoming across same-surfaceEpoch pans before promotion instead of clearing it", () => {
    const { presenter, offscreenCanvases } = createPresenterHarness(128, 64);

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        width: 128,
        height: 64,
        surfaceEpoch: 1,
        completedPasses: PASS_1X_MASK,
        enabledPasses: DEFAULT_ENABLED_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 128, 64, 0xff11_1111)],
      }),
    );
    presenter.paint(16);

    const zoomOutPose: ViewportPose = { ...DEFAULT_POSE, scaleInv: DEFAULT_POSE.scaleInv * 2 };
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 2,
        acknowledgedSeq: 2,
        passIndex: 1,
        completedPasses: 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        width: 128,
        height: 64,
        surfaceEpoch: 2,
        panX: 0,
        panY: 0,
        viewportPose: zoomOutPose,
        tiles: [solidTile(0, 0, 128, 64, 0xff22_2222)],
      }),
    );
    const incomingSurface = offscreenCanvases[1];
    assert.ok(incomingSurface);

    // Panning while #incoming holds pending surfaceEpoch=2 shifts #incoming in place via "copy"
    // compositing rather than wiping the entire #incoming canvas.
    incomingSurface.context.drawCalls.length = 0;
    incomingSurface.context.clearCalls = 0;
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 3,
        renderId: 3,
        acknowledgedSeq: 3,
        passIndex: 1,
        completedPasses: 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        width: 128,
        height: 64,
        surfaceEpoch: 2,
        panX: 12,
        panY: 0,
        viewportPose: {
          ...zoomOutPose,
          centerX: zoomOutPose.centerX - 12 * zoomOutPose.scaleInv,
        },
        tiles: [solidTile(0, 0, 12, 64, 0xff33_3333)],
      }),
    );
    assert.equal(incomingSurface.context.drawCalls.length, 1);
    assert.equal(incomingSurface.context.drawCalls[0]?.compositeOp, "copy");
    assert.equal(incomingSurface.context.clearCalls, 0);
  });

  void it("invalidates retained #base surfaceEpoch on resetSession so reconnect routes through #incoming", () => {
    const { presenter, offscreenCanvases } = createPresenterHarness(64, 64);

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        width: 64,
        height: 64,
        surfaceEpoch: 1,
        panX: 20,
        panY: 0,
        completedPasses: PASS_1X_MASK,
        enabledPasses: DEFAULT_ENABLED_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 64, 64, 0xff11_1111)],
      }),
    );
    presenter.paint(16);
    const oldBase = offscreenCanvases[0];
    assert.ok(oldBase);

    // Server restart resets session and restarts surfaceEpoch at 1, panX = 0: must allocate
    // #incoming rather than pan-shifting the prior session's #base by -20 px.
    presenter.resetSession();
    oldBase.context.drawCalls.length = 0;
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        width: 64,
        height: 64,
        surfaceEpoch: 1,
        panX: 0,
        panY: 0,
        passIndex: 1,
        completedPasses: 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 64, 64, 0xff22_2222)],
      }),
    );
    assert.equal(oldBase.context.drawCalls.length, 0);
    assert.equal(offscreenCanvases.length, 2);
  });

  void it("draws coarse zoom-out #incoming behind crisp #base center over dark matte and promotes at 1x", () => {
    const { presenter, fractalCanvas, offscreenCanvases } = createPresenterHarness(128, 64);

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        width: 128,
        height: 64,
        surfaceEpoch: 1,
        completedPasses: PASS_1X_MASK,
        enabledPasses: DEFAULT_ENABLED_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 128, 64, 0xff11_1111)],
      }),
    );
    presenter.paint(16);

    const zoomOutPose: ViewportPose = { ...DEFAULT_POSE, scaleInv: DEFAULT_POSE.scaleInv * 2 };
    presenter.setTargetPose(zoomOutPose);

    // Coarse pass-0 (1/4096) frame on new surfaceEpoch stays in #incoming behind #base center.
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 2,
        acknowledgedSeq: 2,
        passIndex: 1,
        completedPasses: 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        width: 128,
        height: 64,
        surfaceEpoch: 2,
        viewportPose: zoomOutPose,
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
    const baseSurface = offscreenCanvases[0];
    const incomingSurface = offscreenCanvases[1];
    assert.ok(baseSurface && incomingSurface);
    assert.equal(baseSurface.width, 128);

    fractalCanvas.context.drawCalls.length = 0;
    fractalCanvas.context.clearCalls = 0;
    presenter.paint(32);
    // Order: #incoming covers 100% of zoomOutPose -> no clear needed -> #incoming then #base center.
    assert.equal(fractalCanvas.context.clearCalls, 0);
    assert.equal(fractalCanvas.context.drawCalls.length, 2);
    assert.equal(fractalCanvas.context.drawCalls[0]?.source, incomingSurface);
    assert.equal(fractalCanvas.context.drawCalls[1]?.source, baseSurface);

    // Zooming out further before next pass 0 arrives clears outer margin to dark matte cleanly.
    presenter.setTargetPose({ ...DEFAULT_POSE, scaleInv: DEFAULT_POSE.scaleInv * 3 });
    fractalCanvas.context.drawCalls.length = 0;
    fractalCanvas.context.clearCalls = 0;
    presenter.paint(40);
    assert.equal(fractalCanvas.context.clearCalls, 1);
    assert.equal(fractalCanvas.context.drawCalls.length, 2);

    // Reaching 1x promotes #incoming into #base cleanly and releases old #base.
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 3,
        renderId: 2,
        acknowledgedSeq: 2,
        passIndex: 7,
        completedPasses: (1 << 7) - 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        width: 128,
        height: 64,
        surfaceEpoch: 2,
        viewportPose: zoomOutPose,
        tiles: [solidTile(0, 0, 128, 64, 0xff33_3333)],
      }),
    );
    assert.equal(baseSurface.width, 0);
  });

  void it("skips drawing coarser #incoming over full-coverage sharper #base on 2x/4x zoom-in until promotion", () => {
    const { presenter, fractalCanvas, offscreenCanvases } = createPresenterHarness(128, 64);

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        width: 128,
        height: 64,
        surfaceEpoch: 1,
        completedPasses: PASS_1X_MASK,
        enabledPasses: DEFAULT_ENABLED_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 128, 64, 0xff11_1111)],
      }),
    );
    presenter.paint(16);

    const zoom4x: ViewportPose = { ...DEFAULT_POSE, scaleInv: DEFAULT_POSE.scaleInv / 4 };
    presenter.setTargetPose(zoom4x);
    const baseSurface = offscreenCanvases[0];
    assert.ok(baseSurface);

    // Coarse pass 0 (step = 64) on 4x zoom-in is coarser than 4x-stretched 1x base (effective step 4):
    // must stay in #incoming AND must NOT draw over sharper #base on paint().
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 2,
        acknowledgedSeq: 2,
        passIndex: 1,
        completedPasses: 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        width: 128,
        height: 64,
        surfaceEpoch: 2,
        viewportPose: zoom4x,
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
    assert.equal(baseSurface.width, 128);
    fractalCanvas.context.drawCalls.length = 0;
    presenter.paint(24);
    assert.equal(fractalCanvas.context.drawCalls.length, 1);
    assert.equal(fractalCanvas.context.drawCalls[0]?.source, baseSurface);

    // Pass 4 (1/16, step=4) equals 4x-stretched 1x base -> promotes immediately!
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 3,
        renderId: 2,
        acknowledgedSeq: 2,
        passIndex: 5,
        completedPasses: (1 << 5) - 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        width: 128,
        height: 64,
        surfaceEpoch: 2,
        viewportPose: zoom4x,
        tiles: [solidTile(0, 0, 128, 64, 0xff33_3333)],
      }),
    );
    assert.equal(baseSurface.width, 0);
  });

  void it("clears the display before drawing partial completedPasses=0 surfaces and keeps coarser #incoming hidden across continued zoom-ins", () => {
    const { presenter, fractalCanvas, offscreenCanvases } = createPresenterHarness(128, 64);

    // 1x-only partial frame (completedPasses=0): must clear #fractalCanvas before source-over draw.
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        width: 128,
        height: 64,
        surfaceEpoch: 1,
        passIndex: 6,
        completedPasses: 0,
        enabledPasses: PASS_1X_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 64, 64, 0xff11_1111)],
      }),
    );
    fractalCanvas.context.clearCalls = 0;
    presenter.paint(16);
    assert.equal(fractalCanvas.context.clearCalls, 1);

    // Settle base at 1x, then zoom 2x on #incoming (step=4 -> 2x coarser than 2x-stretched base),
    // and keep zooming #targetPose to 8x: #incoming must still stay hidden behind sharper #base.
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 1,
        width: 128,
        height: 64,
        surfaceEpoch: 1,
        passIndex: 6,
        completedPasses: PASS_1X_MASK,
        enabledPasses: DEFAULT_ENABLED_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 128, 64, 0xff22_2222)],
      }),
    );
    presenter.paint(24);
    const baseSurface = offscreenCanvases[0];
    assert.ok(baseSurface);

    const zoom2x: ViewportPose = { ...DEFAULT_POSE, scaleInv: DEFAULT_POSE.scaleInv * 0.5 };
    const zoom8x: ViewportPose = { ...DEFAULT_POSE, scaleInv: DEFAULT_POSE.scaleInv * 0.125 };
    presenter.setTargetPose(zoom8x);
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 3,
        renderId: 2,
        acknowledgedSeq: 2,
        passIndex: 5,
        completedPasses: (1 << 5) - 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        width: 128,
        height: 64,
        surfaceEpoch: 2,
        viewportPose: zoom2x,
        tiles: [solidTile(0, 0, 128, 64, 0xff33_3333)],
      }),
    );
    fractalCanvas.context.drawCalls.length = 0;
    presenter.paint(32);
    assert.equal(fractalCanvas.context.drawCalls.length, 1);
    assert.equal(fractalCanvas.context.drawCalls[0]?.source, baseSurface);
  });

  void it("holds #base stationary on geometry transitions and swaps immediately when transition pass 0 completes", () => {
    const { presenter, fractalCanvas, offscreenCanvases } = createPresenterHarness(64, 64);

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        renderId: 1,
        width: 64,
        height: 64,
        surfaceEpoch: 1,
        completedPasses: PASS_1X_MASK,
        enabledPasses: DEFAULT_ENABLED_MASK,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 64, 64, 0xff11_1111)],
      }),
    );
    presenter.paint(16);
    const initialBase = offscreenCanvases[0];
    assert.ok(initialBase);

    presenter.markContentTransition(5, "geometry");
    presenter.setTargetPose({ ...DEFAULT_POSE, centerX: 99, scaleInv: 1 });
    fractalCanvas.context.drawCalls.length = 0;
    presenter.paint(32);
    // Geometry transition freezes display pose at base.pose (identity transform).
    assert.deepEqual(fractalCanvas.context.drawCalls.at(-1)?.transform, [1, 0, 0, 1, 0, 0]);

    // Pre-transition frame (ackSeq=4 < 5) does not promote.
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        renderId: 2,
        acknowledgedSeq: 4,
        passIndex: 1,
        completedPasses: 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        width: 64,
        height: 64,
        surfaceEpoch: 2,
        viewportPose: DEFAULT_POSE,
        tiles: [solidTile(0, 0, 64, 64, 0xff22_2222)],
      }),
    );
    assert.equal(initialBase.width, 64);

    // First post-transition frame with pass 0 complete (ackSeq=5) promotes immediately.
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 3,
        renderId: 3,
        acknowledgedSeq: 5,
        passIndex: 1,
        completedPasses: 1,
        enabledPasses: DEFAULT_ENABLED_MASK,
        width: 64,
        height: 64,
        surfaceEpoch: 3,
        viewportPose: { centerX: 0, centerY: 0, scaleInv: 0.05, rotation: 0 },
        tiles: [solidTile(0, 0, 64, 64, 0xff33_3333)],
      }),
    );
    assert.equal(initialBase.width, 0);
  });
});
