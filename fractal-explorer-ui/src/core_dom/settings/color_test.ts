import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import { formatPaletteBackground, hexToRgb, rgbToHex } from "./color.ts";

void describe("color.settings helpers", () => {
  void it("formats RGB channels as zero-padded lowercase hex and round-trips", () => {
    assert.equal(rgbToHex(0, 0, 0), "#000000");
    assert.equal(rgbToHex(7, 15, 255), "#070fff");
    assert.equal(rgbToHex(255, 128, 64), "#ff8040");

    assert.deepEqual(hexToRgb("#000000"), { r: 0, g: 0, b: 0 });
    assert.deepEqual(hexToRgb("#070fff"), { r: 7, g: 15, b: 255 });
    assert.deepEqual(hexToRgb("#FF8040"), { r: 255, g: 128, b: 64 });
  });

  void it("falls back to white when empty and returns flat color for a single stop", () => {
    assert.equal(formatPaletteBackground([]), "#ffffff");
    assert.equal(formatPaletteBackground([["#102030", 64]]), "#102030");
  });

  void it("formats cyclic linear-gradient stops proportional to step counts", () => {
    assert.equal(
      formatPaletteBackground([
        ["#000000", 25],
        ["#ff8000", 75],
      ]),
      "linear-gradient(to right, #000000 0.00%, #ff8000 25.00%, #000000 100%)",
    );
  });

  void it("round-trips all RGB byte channels through hex and formats valid multi-stop gradients", () => {
    fc.assert(
      fc.property(
        fc.integer({ min: 0, max: 255 }),
        fc.integer({ min: 0, max: 255 }),
        fc.integer({ min: 0, max: 255 }),
        (r, g, b) => {
          const hex = rgbToHex(r, g, b);
          assert.match(hex, /^#[0-9a-f]{6}$/);
          assert.deepEqual(hexToRgb(hex), { r, g, b });
          assert.deepEqual(hexToRgb(hex.toUpperCase()), { r, g, b });
        },
      ),
      { numRuns: 100 },
    );

    const stopArbitrary = fc.tuple(
      fc
        .tuple(
          fc.integer({ min: 0, max: 255 }),
          fc.integer({ min: 0, max: 255 }),
          fc.integer({ min: 0, max: 255 }),
        )
        .map(([r, g, b]) => rgbToHex(r, g, b)),
      fc.integer({ min: 1, max: 4_096 }),
    );
    fc.assert(
      fc.property(fc.array(stopArbitrary, { minLength: 2, maxLength: 8 }), stops => {
        const background = formatPaletteBackground(stops);
        assert.ok(background.startsWith("linear-gradient(to right, "));
        assert.ok(background.endsWith(" 100%)"));
      }),
      { numRuns: 100 },
    );
  });
});
