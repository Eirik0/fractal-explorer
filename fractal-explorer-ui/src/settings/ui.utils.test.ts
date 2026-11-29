import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { hexToRgb, rgbToHex } from "./ui.utils.ts";

void describe("ui.utils color helpers", () => {
  void it("formats RGB channels as zero-padded lowercase hex and round-trips", () => {
    assert.equal(rgbToHex(0, 0, 0), "#000000");
    assert.equal(rgbToHex(7, 15, 255), "#070fff");
    assert.equal(rgbToHex(255, 128, 64), "#ff8040");

    assert.deepEqual(hexToRgb("#000000"), [0, 0, 0]);
    assert.deepEqual(hexToRgb("#070fff"), [7, 15, 255]);
    assert.deepEqual(hexToRgb("#FF8040"), [255, 128, 64]);
  });
});
