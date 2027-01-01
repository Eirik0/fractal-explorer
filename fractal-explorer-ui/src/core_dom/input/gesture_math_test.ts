import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import { CLIENT_TRANSFORM_VIEW } from "../../core_protocol/protocol_api.ts";
import {
  clampWheelFrameDelta,
  computeCenterRotationDelta,
  computeMarqueeGeometry,
  computeMarqueeTransform,
  computePinchRotationDelta,
  computePinchZoomFactor,
  computeWheelZoomFactor,
} from "./gesture_math.ts";

void describe("gesture_math", () => {
  void it("converts mouse-wheel and touchpad-pinch deltas with separate sensitivities and clamped accumulation", () => {
    assert.equal(computeWheelZoomFactor(-120, 0, 900), 0.12);
    assert.equal(computeWheelZoomFactor(3, 1, 900), -0.096);
    assert.equal(computeWheelZoomFactor(-0.5, 2, 800), 0.4);
    assert.equal(computeWheelZoomFactor(-1, 2, 800), 0.5);
    assert.equal(computeWheelZoomFactor(1, 2, 800), -0.5);
    assert.equal(computeWheelZoomFactor(0, 0, 900), 0);

    // Touchpad pinch (`ctrlKey: true`) uses 10x sensitivity over regular mouse wheel.
    assert.equal(computeWheelZoomFactor(-12, 0, 900, true), 0.12);
    assert.equal(computeWheelZoomFactor(12, 0, 900, true), -0.12);
    assert.equal(computeWheelZoomFactor(-100, 0, 900, true), 0.5);
    assert.equal(computeWheelZoomFactor(100, 0, 900, true), -0.5);

    assert.ok(Math.abs(clampWheelFrameDelta(0, 0.3) - 0.3) < 1e-12);
    assert.ok(Math.abs(clampWheelFrameDelta(0.3, 0.3) - 0.2) < 1e-12);
    assert.equal(clampWheelFrameDelta(0.5, 0.3), 0);
    assert.ok(Math.abs(clampWheelFrameDelta(0.5, -0.2) + 0.2) < 1e-12);
  });

  void it("maps pinch distance ratios and wrapped rotation deltas while guarding tiny distances", () => {
    assert.ok(Math.abs(computePinchZoomFactor(100, 200) - Math.LN2) < 1e-12);
    assert.ok(Math.abs(computePinchZoomFactor(200, 100) + Math.LN2) < 1e-12);
    assert.equal(computePinchZoomFactor(120, 120), 0);
    assert.equal(computePinchZoomFactor(0, 100), 0);
    assert.equal(computePinchZoomFactor(100, 0.5), 0);

    assert.ok(Math.abs(computePinchRotationDelta(0, Math.PI / 6, 100, 120) - Math.PI / 6) < 1e-12);
    assert.ok(
      Math.abs(computePinchRotationDelta(Math.PI - 0.1, -Math.PI + 0.1, 100, 100) - 0.2) < 1e-12,
    );
    assert.ok(
      Math.abs(computePinchRotationDelta(-Math.PI + 0.1, Math.PI - 0.1, 100, 100) + 0.2) < 1e-12,
    );
    assert.equal(computePinchRotationDelta(0.5, 0.5, 100, 100), 0);
    assert.equal(computePinchRotationDelta(0, 1, 0.5, 100), 0);
    assert.equal(computePinchRotationDelta(0, 1, 100, 0.5), 0);

    // Center-anchored drag rotation around an 800x600 stage (center 400, 300).
    assert.ok(
      Math.abs(
        computeCenterRotationDelta({ x: 500, y: 300 }, { x: 400, y: 400 }, 800, 600) - Math.PI / 2,
      ) < 1e-12,
    );
    assert.ok(
      Math.abs(
        computeCenterRotationDelta({ x: 400, y: 400 }, { x: 500, y: 300 }, 800, 600) + Math.PI / 2,
      ) < 1e-12,
    );
    assert.equal(computeCenterRotationDelta({ x: 400, y: 300 }, { x: 500, y: 300 }, 800, 600), 0);
    assert.equal(computeCenterRotationDelta({ x: 500, y: 300 }, { x: 400, y: 300 }, 800, 600), 0);
    assert.equal(computeCenterRotationDelta({ x: 500, y: 300 }, { x: 400, y: 400 }, 0, 600), 0);
  });

  void it("computes aspect-ratio-matched marquee frames and stage-centered zoom transforms", () => {
    // Wide selection on 800x600 stage (4:3): 200x100 box -> 200x150 prediction frame (4x zoom).
    const wide = computeMarqueeGeometry({ x: 100, y: 100 }, { x: 300, y: 200 }, 800, 600);
    assert.ok(wide);
    assert.equal(wide.canCommit, true);
    assert.deepEqual(wide.selection, { left: 100, top: 100, width: 200, height: 100 });
    assert.deepEqual(wide.frame, { left: 100, top: 75, width: 200, height: 150 });
    assert.equal(wide.zoomRatio, 4);

    // Tall selection: 100x300 box -> 400x300 prediction frame (2x zoom).
    const tall = computeMarqueeGeometry({ x: 300, y: 400 }, { x: 200, y: 100 }, 800, 600);
    assert.ok(tall);
    assert.deepEqual(tall.frame, { left: 50, top: 100, width: 400, height: 300 });
    assert.equal(tall.zoomRatio, 2);

    const command = computeMarqueeTransform(wide, 800, 600, 2);
    assert.ok(command?.type === CLIENT_TRANSFORM_VIEW);
    assert.deepEqual(command.pan, { dx: 400, dy: 300 });
    assert.ok(command.anchored);
    assert.equal(command.anchored.anchorX, 800);
    assert.equal(command.anchored.anchorY, 600);
    assert.ok(Math.abs((command.anchored.logScale ?? 0) - Math.log(4)) < 1e-12);
    assert.equal(command.anchored.deltaRotation, undefined);

    // Stage-centered marquee omits `pan` cleanly.
    const centered = computeMarqueeGeometry({ x: 200, y: 150 }, { x: 600, y: 450 }, 800, 600);
    assert.ok(centered);
    const centeredCommand = computeMarqueeTransform(centered, 800, 600, 2);
    assert.ok(centeredCommand?.type === CLIENT_TRANSFORM_VIEW);
    assert.equal(centeredCommand.pan, undefined);
    assert.ok(centeredCommand.anchored);
    assert.ok(Math.abs((centeredCommand.anchored.logScale ?? 0) - Math.LN2) < 1e-12);

    // Tiny drag (< 8 px) and degenerate stage dimensions cannot commit.
    const tiny = computeMarqueeGeometry({ x: 50, y: 50 }, { x: 55, y: 53 }, 800, 600);
    assert.ok(tiny && !tiny.canCommit);
    assert.equal(computeMarqueeTransform(tiny, 800, 600, 2), undefined);
    assert.equal(computeMarqueeGeometry({ x: 0, y: 0 }, { x: 100, y: 100 }, 0, 600), undefined);
  });

  void it("preserves pinch log-factor antisymmetry and transitivity across arbitrary distances", () => {
    fc.assert(
      fc.property(
        fc.double({ min: 2, max: 500, noNaN: true }),
        fc.double({ min: 2, max: 500, noNaN: true }),
        fc.double({ min: 2, max: 500, noNaN: true }),
        (startDist, endDist, thirdDist) => {
          const f12 = computePinchZoomFactor(startDist, endDist);
          const f21 = computePinchZoomFactor(endDist, startDist);
          const f23 = computePinchZoomFactor(endDist, thirdDist);
          const f13 = computePinchZoomFactor(startDist, thirdDist);
          assert.ok(Math.abs(f12 + f21) < 1e-12);
          assert.ok(Math.abs(f12 + f23 - f13) < 1e-12);
        },
      ),
      { numRuns: 100 },
    );
  });
});
