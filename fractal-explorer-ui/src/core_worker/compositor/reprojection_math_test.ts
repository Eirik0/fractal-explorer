import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import { CLIENT_TRANSFORM_VIEW } from "../../core_protocol/protocol_api.ts";
import { type ViewportPose } from "../../core_protocol/transport_api.ts";
import { type AffineMatrix2d, computeReprojectionPlan } from "./reprojection_math.ts";
import {
  type SurfaceSize,
  applyViewTransformToPose,
  poseToViewportView,
  resizeViewportPose,
} from "./viewport_pose.ts";

function pixelToComplex(
  pose: ViewportPose,
  size: SurfaceSize,
  pixelX: number,
  pixelY: number,
): { readonly x: number; readonly y: number } {
  const cosRotation = pose.rotation === 0 ? 1 : Math.cos(pose.rotation);
  const sinRotation = pose.rotation === 0 ? 0 : Math.sin(pose.rotation);
  const deltaX = pixelX - size.width * 0.5;
  const deltaY = pixelY - size.height * 0.5;
  return {
    x: pose.centerX + pose.scaleInv * (deltaX * cosRotation + deltaY * sinRotation),
    y: pose.centerY + pose.scaleInv * (deltaX * sinRotation - deltaY * cosRotation),
  };
}

function applyAffine(
  matrix: AffineMatrix2d,
  pixelX: number,
  pixelY: number,
): { readonly x: number; readonly y: number } {
  return {
    x: matrix.a * pixelX + matrix.c * pixelY + matrix.e,
    y: matrix.b * pixelX + matrix.d * pixelY + matrix.f,
  };
}

function assertClose(actual: number, expected: number, tolerance: number, label: string): void {
  assert.ok(
    Math.abs(actual - expected) <= tolerance,
    `${label}: expected ${expected.toString()}, got ${actual.toString()}`,
  );
}

const finitePoseArbitrary = fc.record({
  centerX: fc.double({ min: -2, max: 2, noNaN: true }),
  centerY: fc.double({ min: -2, max: 2, noNaN: true }),
  scaleInv: fc.double({ min: 1e-4, max: 0.05, noNaN: true }),
  rotation: fc.double({ min: -Math.PI, max: Math.PI, noNaN: true }),
});

void describe("reprojection_math", () => {
  void it("maps pan, zoom, rotation, and resize with exact CartesianSpace signs and warp flags", () => {
    const size: SurfaceSize = { width: 800, height: 600 };
    const initial: ViewportPose = { centerX: -0.5, centerY: 0, scaleInv: 0.005, rotation: 0 };

    // Pan (+100, +40): exact integer translation does not cover viewport.
    const panned = applyViewTransformToPose(initial, size, {
      type: CLIENT_TRANSFORM_VIEW,
      pan: { dx: 100, dy: 40 },
    });
    const panPlan = computeReprojectionPlan(initial, size, panned, size);
    assert.equal(panPlan.coversViewport, false);
    assert.equal(panPlan.matrix.a, 1);
    assert.equal(panPlan.matrix.d, 1);
    assert.equal(panPlan.matrix.e, 100);
    assert.equal(panPlan.matrix.f, 40);

    // Zoom-out: scaleRatio < 1 leaves outer margin uncovered; zoom-in around center covers 100%.
    const zoomedOut = applyViewTransformToPose(initial, size, {
      type: CLIENT_TRANSFORM_VIEW,
      anchored: { anchorX: 400, anchorY: 300, logScale: -0.5 },
    });
    const zoomOutPlan = computeReprojectionPlan(initial, size, zoomedOut, size);
    assert.ok(zoomOutPlan.scaleRatio < 1);
    assert.equal(zoomOutPlan.coversViewport, false);
    const zoomedIn = applyViewTransformToPose(initial, size, {
      type: CLIENT_TRANSFORM_VIEW,
      anchored: { anchorX: 400, anchorY: 300, logScale: 0.5 },
    });
    const zoomInPlan = computeReprojectionPlan(initial, size, zoomedIn, size);
    assert.ok(zoomInPlan.scaleRatio > 1);
    assert.equal(zoomInPlan.coversViewport, true);

    // Clockwise +90 deg rotation around center moves 3 o'clock (500, 300) to 6 o'clock (400, 400).
    const rotated = applyViewTransformToPose(initial, size, {
      type: CLIENT_TRANSFORM_VIEW,
      anchored: { anchorX: 400, anchorY: 300, deltaRotation: Math.PI / 2 },
    });
    const rotatePlan = computeReprojectionPlan(initial, size, rotated, size);
    assert.equal(rotatePlan.coversViewport, false);
    // Zooming in >= 2x while rotating keeps all 4 viewport corners covered inside the source frame.
    const zoomedRotated = applyViewTransformToPose(initial, size, {
      type: CLIENT_TRANSFORM_VIEW,
      anchored: { anchorX: 400, anchorY: 300, logScale: Math.log(2.5), deltaRotation: Math.PI / 4 },
    });
    assert.equal(computeReprojectionPlan(initial, size, zoomedRotated, size).coversViewport, true);
    const mapped = applyAffine(rotatePlan.matrix, 500, 300);
    assertClose(mapped.x, 400, 1e-10, "rotated 3 o'clock -> 6 o'clock x");
    assertClose(mapped.y, 400, 1e-10, "rotated 3 o'clock -> 6 o'clock y");

    // Area-preserving 2x resize halves scaleInv and preserves span in poseToViewportView.
    const resizedSize: SurfaceSize = { width: 1600, height: 1200 };
    const resized = resizeViewportPose(initial, size, resizedSize);
    const resizePlan = computeReprojectionPlan(initial, size, resized, resizedSize);
    assertClose(resizePlan.scaleRatio, 2, 1e-12, "2x resize scaleRatio");
    assertClose(
      poseToViewportView(initial, size).span,
      poseToViewportView(resized, resizedSize).span,
      1e-12,
      "resize preserves ViewportView.span",
    );
  });

  void it("rejects off-screen quads and extreme Canvas 2D scale ratios cleanly", () => {
    const small: SurfaceSize = { width: 400, height: 300 };
    const base: ViewportPose = { centerX: 0, centerY: 0, scaleInv: 0.01, rotation: 0 };
    const offScreen: ViewportPose = { centerX: -4.5, centerY: 0, scaleInv: 0.01, rotation: 0 };
    assert.equal(computeReprojectionPlan(base, small, offScreen, small).intersectsViewport, false);
    const extremeTarget: ViewportPose = { centerX: 0, centerY: 0, scaleInv: 1e-8, rotation: 0 };
    assert.equal(
      computeReprojectionPlan(base, small, extremeTarget, small).intersectsViewport,
      false,
    );
  });

  void it("preserves fixed-point anchor invariance and complex-plane reprojection parity across arbitrary transforms", () => {
    const surfaceSizeArbitrary = fc.record({
      width: fc.integer({ min: 64, max: 1600 }),
      height: fc.integer({ min: 64, max: 1200 }),
    });
    fc.assert(
      fc.property(
        fc.record({
          pose: finitePoseArbitrary,
          size: surfaceSizeArbitrary,
          anchorX: fc.double({ min: 0, max: 1600, noNaN: true }),
          anchorY: fc.double({ min: 0, max: 1200, noNaN: true }),
          logScale: fc.double({ min: -2, max: 2, noNaN: true }),
          deltaRotation: fc.double({ min: -Math.PI, max: Math.PI, noNaN: true }),
          fractionX: fc.double({ min: 0, max: 1, noNaN: true }),
          fractionY: fc.double({ min: 0, max: 1, noNaN: true }),
        }),
        ({ pose, size, anchorX, anchorY, logScale, deltaRotation, fractionX, fractionY }) => {
          const anchorBefore = pixelToComplex(pose, size, anchorX, anchorY);
          const next = applyViewTransformToPose(pose, size, {
            type: CLIENT_TRANSFORM_VIEW,
            anchored: { anchorX, anchorY, logScale, deltaRotation },
          });
          const anchorAfter = pixelToComplex(next, size, anchorX, anchorY);
          assertClose(anchorAfter.x, anchorBefore.x, 1e-9, "anchor Re invariance");
          assertClose(anchorAfter.y, anchorBefore.y, 1e-9, "anchor Im invariance");

          const plan = computeReprojectionPlan(pose, size, next, size);
          if (!plan.intersectsViewport) {
            return;
          }
          const sampleX = fractionX * size.width;
          const sampleY = fractionY * size.height;
          const sourceComplex = pixelToComplex(pose, size, sampleX, sampleY);
          const mappedPixel = applyAffine(plan.matrix, sampleX, sampleY);
          const targetComplex = pixelToComplex(next, size, mappedPixel.x, mappedPixel.y);
          assertClose(targetComplex.x, sourceComplex.x, 1e-7, "reprojected complex Re");
          assertClose(targetComplex.y, sourceComplex.y, 1e-7, "reprojected complex Im");
        },
      ),
      { numRuns: 100 },
    );
  });
});
