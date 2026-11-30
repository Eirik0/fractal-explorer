import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { isSingleBitMask, quantizeLogSliderValue, toggleBitMask } from "./ui.utils.ts";

void describe("ui.utils helpers", () => {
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
