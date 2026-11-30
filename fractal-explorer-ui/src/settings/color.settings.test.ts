import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { formatPaletteBackground, hexToRgb, rgbToHex } from "./color.settings.ts";

void describe("color.settings helpers", () => {
  void it("formats RGB channels as zero-padded lowercase hex and round-trips", () => {
    assert.equal(rgbToHex(0, 0, 0), "#000000");
    assert.equal(rgbToHex(7, 15, 255), "#070fff");
    assert.equal(rgbToHex(255, 128, 64), "#ff8040");

    assert.deepEqual(hexToRgb("#000000"), [0, 0, 0]);
    assert.deepEqual(hexToRgb("#070fff"), [7, 15, 255]);
    assert.deepEqual(hexToRgb("#FF8040"), [255, 128, 64]);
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
});
