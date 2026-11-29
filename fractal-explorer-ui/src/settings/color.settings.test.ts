import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { formatPaletteBackground } from "./color.settings.ts";

void describe("formatPaletteBackground", () => {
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
