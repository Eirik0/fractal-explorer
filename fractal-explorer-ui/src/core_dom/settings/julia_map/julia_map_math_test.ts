import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  KEYBOARD_FINE_NUDGE_STEP,
  KEYBOARD_NUDGE_STEP,
  MANDELBROT_MAP_CENTER_X,
  MANDELBROT_MAP_CENTER_Y,
  mandelbrotPointToNormalized,
  nudgeCoordinate,
  pixelToMandelbrotPoint,
  resolveMapArrowDelta,
} from "./julia_map_math.ts";

void describe("julia_map_math", () => {
  void it("maps pixel coordinates symmetrically to the Mandelbrot c-plane and clamps edges", () => {
    const center = pixelToMandelbrotPoint(120, 120, 240, 240);
    assert.deepEqual(center, { cx: MANDELBROT_MAP_CENTER_X, cy: MANDELBROT_MAP_CENTER_Y });

    const topLeft = pixelToMandelbrotPoint(0, 0, 240, 240);
    assert.deepEqual(topLeft, { cx: -2.15, cy: 1.4 });

    const bottomRight = pixelToMandelbrotPoint(240, 240, 240, 240);
    assert.deepEqual(bottomRight, { cx: 0.65, cy: -1.4 });

    // Out-of-bounds drag clamps cleanly to edge coordinates.
    assert.deepEqual(pixelToMandelbrotPoint(-40, 400, 240, 240), {
      cx: topLeft.cx,
      cy: bottomRight.cy,
    });
  });

  void it("projects complex points into unit reticle coordinates and flags out-of-bounds points", () => {
    assert.deepEqual(mandelbrotPointToNormalized(MANDELBROT_MAP_CENTER_X, 0), {
      x: 0.5,
      y: 0.5,
      inBounds: true,
    });

    const outside = mandelbrotPointToNormalized(5, -5);
    assert.deepEqual(outside, { x: 1, y: 1, inBounds: false });
  });

  void it("round-trips pixel -> complex -> normalized coordinates across interior and edge points", () => {
    for (const px of [0, 30, 120, 195, 240]) {
      for (const py of [0, 45, 120, 210, 240]) {
        const point = pixelToMandelbrotPoint(px, py, 240, 240);
        const normalized = mandelbrotPointToNormalized(point.cx, point.cy);
        assert.equal(normalized.inBounds, true);
        assert.ok(Math.abs(normalized.x - px / 240) <= 1e-6);
        assert.ok(Math.abs(normalized.y - py / 240) <= 1e-6);
      }
    }
  });

  void it("resolves 1-axis normal and Shift fine keyboard nudges without precision drift", () => {
    assert.deepEqual(resolveMapArrowDelta("ArrowLeft", false), {
      dx: -KEYBOARD_NUDGE_STEP,
      dy: 0,
    });
    assert.deepEqual(resolveMapArrowDelta("ArrowRight", true), {
      dx: KEYBOARD_FINE_NUDGE_STEP,
      dy: 0,
    });
    assert.deepEqual(resolveMapArrowDelta("ArrowUp", false), {
      dx: 0,
      dy: KEYBOARD_NUDGE_STEP,
    });
    assert.deepEqual(resolveMapArrowDelta("ArrowDown", true), {
      dx: 0,
      dy: -KEYBOARD_FINE_NUDGE_STEP,
    });
    assert.equal(resolveMapArrowDelta("Enter", false), undefined);

    assert.equal(nudgeCoordinate(0.1, 0.2), 0.3);
    assert.equal(Object.is(nudgeCoordinate(-0.01, 0.01), 0), true);
    assert.equal(nudgeCoordinate(1e10, 0.01), 1e10 + 0.01);
  });
});
