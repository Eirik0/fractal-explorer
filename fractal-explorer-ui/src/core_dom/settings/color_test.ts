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

  void it("formats discrete hard-stop bands for low-step segments and smooth stops for dense segments", () => {
    // Two colors with 1 step each match Rust Palette::new -> two flat 50% bands with zero gray.
    assert.equal(
      formatPaletteBackground([
        ["#000000", 1],
        ["#ffffff", 1],
      ]),
      "linear-gradient(to right, #000000 0.00% 50.00%, #ffffff 50.00% 100%)",
    );

    // Two colors with 2 steps each -> four exact discrete bands matching fade_to_color rounding.
    assert.equal(
      formatPaletteBackground([
        ["#000000", 2],
        ["#ffffff", 2],
      ]),
      "linear-gradient(to right, #000000 0.00% 25.00%, #808080 25.00% 50.00%, #ffffff 50.00% 75.00%, #808080 75.00% 100%)",
    );

    // Mixed low-step and dense segments keep sharp boundaries around the 1-step slice.
    assert.equal(
      formatPaletteBackground([
        ["#000000", 1],
        ["#ffffff", 99],
      ]),
      "linear-gradient(to right, #000000 0.00% 1.00%, #ffffff 1.00%, #000000 100%)",
    );
    assert.equal(
      formatPaletteBackground([
        ["#000000", 99],
        ["#ffffff", 1],
      ]),
      "linear-gradient(to right, #000000 0.00%, #ffffff 99.00%, #ffffff 99.00% 100%)",
    );

    // Dense segments (> 32 steps) stay compact smooth CSS stops.
    assert.equal(
      formatPaletteBackground([
        ["#000000", 64],
        ["#ff8000", 192],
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
