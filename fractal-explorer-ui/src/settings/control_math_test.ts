import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  clampNumber,
  isSingleBitMask,
  quantizeLogSliderValue,
  toggleBitMask,
} from "./control_math.ts";

void describe("control_math helpers", () => {
  void it("clamps numbers to closed [min, max] intervals", () => {
    assert.equal(clampNumber(-5, 1, 10), 1);
    assert.equal(clampNumber(6, 1, 10), 6);
    assert.equal(clampNumber(42, 1, 10), 10);
  });

  void it("quantizes logarithmic slider exponents to 2 significant digits within bounds", () => {
    assert.equal(quantizeLogSliderValue(0, 1, 1_000_000), 1);
    assert.equal(quantizeLogSliderValue(2.39794, 1, 1_000_000), 250);
    assert.equal(quantizeLogSliderValue(5, 1, 1_000_000), 100_000);
    assert.equal(quantizeLogSliderValue(7, 1, 1_000_000), 1_000_000);
  });

  void it("toggles pass bitmasks and detects single-bit masks", () => {
    assert.equal(toggleBitMask(0b1_0100, 10, true), 0b100_0001_0100);
    assert.equal(toggleBitMask(0b1_0100, 4, false), 0b100);

    assert.equal(isSingleBitMask(0), false);
    assert.equal(isSingleBitMask(1 << 4), true);
    assert.equal(isSingleBitMask(1 << 10), true);
    assert.equal(isSingleBitMask((1 << 4) | (1 << 10)), false);
  });
});
