import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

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

  void it("preserves clamping, log-slider monotonicity, and bitmask toggle invariants", () => {
    fc.assert(
      fc.property(
        fc.double({ min: -1e6, max: 1e6, noNaN: true }),
        fc.double({ min: -1e5, max: 1e5, noNaN: true }),
        fc.double({ min: 0, max: 1e5, noNaN: true }),
        (value, minVal, span) => {
          const maxVal = minVal + span;
          const clamped = clampNumber(value, minVal, maxVal);
          assert.ok(clamped >= minVal && clamped <= maxVal);
          assert.equal(clampNumber(clamped, minVal, maxVal), clamped);
        },
      ),
      { numRuns: 100 },
    );

    fc.assert(
      fc.property(
        fc.double({ min: 0, max: 6, noNaN: true }),
        fc.double({ min: 0, max: 6, noNaN: true }),
        (a, b) => {
          const low = Math.min(a, b);
          const high = Math.max(a, b);
          const qLow = quantizeLogSliderValue(low, 1, 1_000_000);
          const qHigh = quantizeLogSliderValue(high, 1, 1_000_000);
          assert.ok(qLow >= 1 && qLow <= 1_000_000);
          assert.ok(qHigh >= 1 && qHigh <= 1_000_000);
          assert.ok(qLow <= qHigh);
        },
      ),
      { numRuns: 100 },
    );

    fc.assert(
      fc.property(
        fc.integer({ min: 0, max: 0x0fff }),
        fc.integer({ min: 0, max: 11 }),
        (mask, bit) => {
          const setMask = toggleBitMask(mask, bit, true);
          assert.notEqual(setMask & (1 << bit), 0);
          const clearedMask = toggleBitMask(setMask, bit, false);
          assert.equal(clearedMask & (1 << bit), 0);
          assert.equal(isSingleBitMask(1 << bit), true);
        },
      ),
      { numRuns: 100 },
    );
  });
});
