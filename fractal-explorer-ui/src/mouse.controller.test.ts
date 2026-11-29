import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { normalizeWheelDelta } from "./mouse.controller.ts";

void describe("normalizeWheelDelta", () => {
  void it("preserves pixel wheel deltas and scales line and page modes", () => {
    assert.equal(normalizeWheelDelta(-120, 0, 900), -120);
    assert.equal(normalizeWheelDelta(3, 1, 900), 96);
    assert.equal(normalizeWheelDelta(-0.5, 2, 800), -400);
  });
});
