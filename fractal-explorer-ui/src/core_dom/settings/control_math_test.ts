import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import {
  clampNumber,
  isSingleBitMask,
  quantizeIntegerStep,
  quantizeLogSliderValue,
  stepIntegerSlider,
  toggleBitMask,
} from "./control_math.ts";

void describe("control_math helpers", () => {
  void it("clamps numbers to closed [min, max] intervals", () => {
    assert.equal(clampNumber(-5, 1, 10), 1);
    assert.equal(clampNumber(6, 1, 10), 6);
    assert.equal(clampNumber(42, 1, 10), 10);
  });

  void it("quantizes integer-stepped values relative to min without exceeding the highest valid step", () => {
    assert.equal(quantizeIntegerStep(120, 0, 2000, 50), 100);
    assert.equal(quantizeIntegerStep(125, 0, 2000, 50), 150);
    assert.equal(quantizeIntegerStep(-10, 0, 2000, 50), 0);
    assert.equal(quantizeIntegerStep(2500, 0, 2000, 50), 2000);
    assert.equal(quantizeIntegerStep(80, 10, 180, 50), 60);
    assert.equal(quantizeIntegerStep(175, 10, 180, 50), 160);
    assert.equal(quantizeIntegerStep(99, 5, 5, 1), 5);
  });

  void it("steps integer sliders to adjacent valid ticks from both aligned and unaligned values", () => {
    assert.equal(stepIntegerSlider(120, 0, 2000, 50, 1), 150);
    assert.equal(stepIntegerSlider(120, 0, 2000, 50, -1), 100);
    assert.equal(stepIntegerSlider(100, 0, 2000, 50, 1), 150);
    assert.equal(stepIntegerSlider(100, 0, 2000, 50, -1), 50);
    assert.equal(stepIntegerSlider(0, 0, 2000, 50, -1), 0);
    assert.equal(stepIntegerSlider(0, 0, 2000, 50, 1), 50);
    assert.equal(stepIntegerSlider(2000, 0, 2000, 50, 1), 2000);
    assert.equal(stepIntegerSlider(2000, 0, 2000, 50, -1), 1950);
    assert.equal(stepIntegerSlider(175, 10, 180, 50, 1), 175);
    assert.equal(stepIntegerSlider(175, 10, 180, 50, -1), 160);
    assert.equal(stepIntegerSlider(5, 5, 5, 1, 1), 5);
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
        (value, minValue, span) => {
          const maxValue = minValue + span;
          const clamped = clampNumber(value, minValue, maxValue);
          assert.ok(clamped >= minValue && clamped <= maxValue);
          assert.equal(clampNumber(clamped, minValue, maxValue), clamped);
        },
      ),
      { numRuns: 100 },
    );

    fc.assert(
      fc.property(
        fc.double({ min: -1e5, max: 1e5, noNaN: true }),
        fc.integer({ min: -500, max: 500 }),
        fc.integer({ min: 0, max: 5000 }),
        fc.integer({ min: 1, max: 200 }),
        (raw, minValue, span, step) => {
          const maxValue = minValue + span;
          const quantized = quantizeIntegerStep(raw, minValue, maxValue, step);
          assert.ok(quantized >= minValue && quantized <= maxValue);
          assert.equal((quantized - minValue) % step, 0);
          assert.equal(quantizeIntegerStep(quantized, minValue, maxValue, step), quantized);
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
