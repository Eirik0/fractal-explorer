import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { computeViewportSizes } from "./viewport.ts";

void describe("computeViewportSizes", () => {
  void it("scales both fractal and overlay canvases by pixelRatio when HiDPI is enabled", () => {
    assert.deepEqual(computeViewportSizes(1000, 500, 2, true), [2000, 1000, 2000, 1000, 2]);
  });

  void it("keeps overlay at native pixelRatio when fractal HiDPI rendering is disabled", () => {
    assert.deepEqual(computeViewportSizes(1000, 500, 2, false), [1000, 500, 2000, 1000, 1]);
  });

  void it("suppresses zero-pixel minimized window dimensions", () => {
    assert.equal(computeViewportSizes(0, 500, 2, true), undefined);
    assert.equal(computeViewportSizes(800, 0, 1, false), undefined);
  });

  void it("clamps oversized viewports proportionally to server dimension and 32 Mpx area limits", () => {
    const areaClamped = computeViewportSizes(11_520, 6_480, 1, false);
    assert.ok(areaClamped);
    const [areaWidth, areaHeight, , , areaScale] = areaClamped;
    assert.ok(areaWidth <= 16_384 && areaHeight <= 16_384);
    assert.ok(areaWidth * areaHeight <= 33_554_432);
    assert.equal(areaScale, areaWidth / 11_520);

    const dimClamped = computeViewportSizes(20_000, 100, 1, false);
    assert.ok(dimClamped);
    const [dimWidth, dimHeight, , , dimScale] = dimClamped;
    assert.equal(dimWidth, 16_384);
    assert.ok(dimHeight >= 1 && dimWidth * dimHeight <= 33_554_432);
    assert.equal(dimScale, dimWidth / 20_000);
  });
});
