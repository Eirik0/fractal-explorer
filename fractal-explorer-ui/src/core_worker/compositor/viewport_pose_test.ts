import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import {
  type AnchoredTransform,
  CLIENT_TRANSFORM_VIEW,
  type PanDelta,
} from "../../core_protocol/protocol_api.ts";
import { type ViewportPose } from "../../core_protocol/transport_api.ts";
import {
  type SurfaceSize,
  type ViewportViewPayload,
  applyViewTransformToPose,
  arePosesEqual,
  isValidCartesianPose,
  normalizeRotation,
  poseToViewportView,
  resizeViewportPose,
} from "./viewport_pose.ts";

interface GoldenTransformCase {
  readonly name: string;
  readonly size: SurfaceSize;
  readonly initialView: ViewportViewPayload;
  readonly transform: {
    readonly pan?: PanDelta;
    readonly anchored?: AnchoredTransform;
  };
  readonly expectUnchanged?: boolean;
  readonly tolerance: number;
  readonly expectedPose: ViewportPose;
  readonly expectedView: ViewportViewPayload;
}

interface GoldenResizeCase {
  readonly name: string;
  readonly previousSize: SurfaceSize;
  readonly nextSize: SurfaceSize;
  readonly initialView: ViewportViewPayload;
  readonly tolerance: number;
  readonly expectedPose: ViewportPose;
  readonly expectedView: ViewportViewPayload;
}

interface GoldenCartesianSpaceSuite {
  readonly transforms: readonly GoldenTransformCase[];
  readonly resizes: readonly GoldenResizeCase[];
}

const GOLDEN_CARTESIAN_SPACE_URL = new URL(
  "../../../../crates/fractal_state/src/cartesian-space.golden.json",
  import.meta.url,
);

function assertGoldenClose(
  actual: number,
  expected: number,
  tolerance: number,
  label: string,
): void {
  const allowed = tolerance * Math.max(Math.abs(expected), 1);
  assert.ok(
    Math.abs(actual - expected) <= allowed,
    `${label}: expected ${expected.toString()}, got ${actual.toString()} (allowed <= ${allowed.toString()})`,
  );
}

function poseFromGoldenView(size: SurfaceSize, view: ViewportViewPayload): ViewportPose {
  return {
    centerX: view.centerX,
    centerY: view.centerY,
    scaleInv: view.span / Math.sqrt(size.width * size.height),
    rotation: view.rotation,
  };
}

void describe("viewport_pose", () => {
  void it("matches Rust CartesianSpace across all golden transforms, resizes, and ULP-floor boundaries", () => {
    const suite = JSON.parse(
      readFileSync(GOLDEN_CARTESIAN_SPACE_URL, "utf8"),
    ) as GoldenCartesianSpaceSuite;
    assert.ok(suite.transforms.length > 0);
    assert.ok(suite.resizes.length > 0);

    for (const testCase of suite.transforms) {
      const initialPose = poseFromGoldenView(testCase.size, testCase.initialView);
      const actualPose = applyViewTransformToPose(initialPose, testCase.size, {
        type: CLIENT_TRANSFORM_VIEW,
        ...testCase.transform,
      });
      if (testCase.expectUnchanged === true) {
        assert.equal(
          arePosesEqual(actualPose, initialPose),
          true,
          `${testCase.name} must leave pose unchanged at ULP floor`,
        );
      }
      const actualView = poseToViewportView(actualPose, testCase.size);
      assertGoldenClose(
        actualPose.centerX,
        testCase.expectedPose.centerX,
        testCase.tolerance,
        `${testCase.name}.pose.centerX`,
      );
      assertGoldenClose(
        actualPose.centerY,
        testCase.expectedPose.centerY,
        testCase.tolerance,
        `${testCase.name}.pose.centerY`,
      );
      assertGoldenClose(
        actualPose.scaleInv,
        testCase.expectedPose.scaleInv,
        testCase.tolerance,
        `${testCase.name}.pose.scaleInv`,
      );
      assertGoldenClose(
        actualPose.rotation,
        testCase.expectedPose.rotation,
        testCase.tolerance,
        `${testCase.name}.pose.rotation`,
      );
      assertGoldenClose(
        actualView.span,
        testCase.expectedView.span,
        testCase.tolerance,
        `${testCase.name}.view.span`,
      );
      assertGoldenClose(
        actualView.rotation,
        testCase.expectedView.rotation,
        testCase.tolerance,
        `${testCase.name}.view.rotation`,
      );
      if (testCase.expectedPose.rotation === 0) {
        assert.ok(Object.is(actualPose.rotation, 0), `${testCase.name} must normalize to +0`);
      }
    }

    for (const testCase of suite.resizes) {
      const initialPose = poseFromGoldenView(testCase.previousSize, testCase.initialView);
      const actualPose = resizeViewportPose(initialPose, testCase.previousSize, testCase.nextSize);
      const actualView = poseToViewportView(actualPose, testCase.nextSize);
      assertGoldenClose(
        actualPose.centerX,
        testCase.expectedPose.centerX,
        testCase.tolerance,
        `${testCase.name}.pose.centerX`,
      );
      assertGoldenClose(
        actualPose.centerY,
        testCase.expectedPose.centerY,
        testCase.tolerance,
        `${testCase.name}.pose.centerY`,
      );
      assertGoldenClose(
        actualPose.scaleInv,
        testCase.expectedPose.scaleInv,
        testCase.tolerance,
        `${testCase.name}.pose.scaleInv`,
      );
      assertGoldenClose(
        actualPose.rotation,
        testCase.expectedPose.rotation,
        testCase.tolerance,
        `${testCase.name}.pose.rotation`,
      );
      assertGoldenClose(
        actualView.span,
        testCase.expectedView.span,
        testCase.tolerance,
        `${testCase.name}.view.span`,
      );
    }
  });

  void it("saturates cleanly at the f64 ULP floor and normalizes angles into (-PI, PI]", () => {
    const size: SurfaceSize = { width: 1920, height: 1080 };
    let pose: ViewportPose = { centerX: -0.75, centerY: 0.1, scaleInv: 0.004, rotation: 0 };

    for (let step = 0; step < 80; step += 1) {
      pose = applyViewTransformToPose(pose, size, {
        type: CLIENT_TRANSFORM_VIEW,
        anchored: { anchorX: 960, anchorY: 540, logScale: 0.5 },
      });
    }
    assert.equal(isValidCartesianPose(pose, size), true);
    const pushedPastFloor = applyViewTransformToPose(pose, size, {
      type: CLIENT_TRANSFORM_VIEW,
      anchored: { anchorX: 960, anchorY: 540, logScale: 0.5 },
    });
    assert.equal(arePosesEqual(pushedPastFloor, pose), true);
    const zoomedBackOut = applyViewTransformToPose(pose, size, {
      type: CLIENT_TRANSFORM_VIEW,
      anchored: { anchorX: 960, anchorY: 540, logScale: -0.5 },
    });
    assert.ok(zoomedBackOut.scaleInv > pose.scaleInv);

    assert.ok(Object.is(normalizeRotation(-0), 0));
    assert.ok(Object.is(normalizeRotation(Math.PI * 2), 0));
    assert.ok(Object.is(normalizeRotation(-Math.PI * 2), 0));
    assert.equal(normalizeRotation(0.6), 0.6);
  });
});
