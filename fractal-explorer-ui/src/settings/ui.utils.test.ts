import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { hexToRgb, isSingleBitMask, quantizeLogSliderValue, rgbToHex, toggleBitMask } from "./ui.utils.ts";

void describe("ui.utils helpers", () => {
  void it("formats RGB channels as zero-padded lowercase hex and round-trips", () => {
    assert.equal(rgbToHex(0, 0, 0), "#000000");
    assert.equal(rgbToHex(7, 15, 255), "#070fff");
    assert.equal(rgbToHex(255, 128, 64), "#ff8040");

    assert.deepEqual(hexToRgb("#000000"), [0, 0, 0]);
    assert.deepEqual(hexToRgb("#070fff"), [7, 15, 255]);
    assert.deepEqual(hexToRgb("#FF8040"), [255, 128, 64]);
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
