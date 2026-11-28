import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { clampNumber, hexToRgb, rgbToHex } from "./ui.utils.ts";

void describe("ui.utils numeric and color helpers", () => {
  void it("clamps numbers across lower, interior, and upper bounds", () => {
    assert.equal(clampNumber(-12, 1, 100), 1);
    assert.equal(clampNumber(42.5, 1, 100), 42.5);
    assert.equal(clampNumber(250, 1, 100), 100);
    assert.equal(clampNumber(5, 5, 5), 5);
  });

  void it("formats RGB channels as zero-padded lowercase hex and round-trips", () => {
    assert.equal(rgbToHex(0, 0, 0), "#000000");
    assert.equal(rgbToHex(7, 15, 255), "#070fff");
    assert.equal(rgbToHex(255, 128, 64), "#ff8040");

    assert.deepEqual(hexToRgb("#000000"), [0, 0, 0]);
    assert.deepEqual(hexToRgb("#070fff"), [7, 15, 255]);
    assert.deepEqual(hexToRgb("#FF8040"), [255, 128, 64]);
  });
});
