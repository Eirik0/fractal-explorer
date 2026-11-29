import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { isResetViewShortcut } from "./keyboard.controller.ts";

void describe("isResetViewShortcut", () => {
  void it("matches unmodified R and Home keys outside form inputs", () => {
    assert.equal(isResetViewShortcut("r", false, false, undefined), true);
    assert.equal(isResetViewShortcut("R", false, false, "BODY"), true);
    assert.equal(isResetViewShortcut("Home", false, false, "BUTTON"), true);
    assert.equal(isResetViewShortcut("Escape", false, false, "BODY"), false);
  });

  void it("ignores modified, repeated, and form-input key events", () => {
    assert.equal(isResetViewShortcut("r", true, false, "BODY"), false);
    assert.equal(isResetViewShortcut("Home", true, false, "BODY"), false);
    assert.equal(isResetViewShortcut("r", false, true, "BODY"), false);
    assert.equal(isResetViewShortcut("r", false, false, "INPUT"), false);
    assert.equal(isResetViewShortcut("Home", false, false, "SELECT"), false);
  });
});
