import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { computeViewportSizes } from "./viewport.ts";

void describe("computeViewportSizes", () => {
  void it("scales both fractal and overlay canvases by pixelRatio when HiDPI is enabled", () => {
    assert.deepEqual(computeViewportSizes(1000, 500, 2, true), [2000, 1000, 2000, 1000]);
  });

  void it("keeps overlay at native pixelRatio when fractal HiDPI rendering is disabled", () => {
    assert.deepEqual(computeViewportSizes(1000, 500, 2, false), [1000, 500, 2000, 1000]);
  });

  void it("suppresses zero-pixel minimized window dimensions", () => {
    assert.equal(computeViewportSizes(0, 500, 2, true), undefined);
    assert.equal(computeViewportSizes(800, 0, 1, false), undefined);
  });
});
