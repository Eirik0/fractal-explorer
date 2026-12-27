import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  CANVAS_NAVIGATION_ACTIONS,
  PRESETS_TOGGLE_KEY_UPPER,
  RESET_VIEW_HOME_KEY,
  RESET_VIEW_KEY_UPPER,
  SHORTCUT_SECTIONS,
  SHORTCUT_TOGGLE_KEY,
} from "./shortcut_registry.ts";

void describe("shortcut_registry", () => {
  void it("documents every keyboard binding handled by the keyboard controller", () => {
    const keyboardSection = SHORTCUT_SECTIONS.find(section => section.title === "Keyboard");
    assert.ok(keyboardSection);
    const documentedKeys = new Set(keyboardSection.entries.flatMap(entry => entry.keys));

    for (const expectedKey of [
      "←",
      "→",
      "↑",
      "↓",
      "+",
      "=",
      "-",
      "_",
      "[",
      "]",
      RESET_VIEW_KEY_UPPER,
      RESET_VIEW_HOME_KEY,
      PRESETS_TOGGLE_KEY_UPPER,
      SHORTCUT_TOGGLE_KEY,
      "Esc",
    ]) {
      assert.ok(documentedKeys.has(expectedKey), `Missing documented key ${expectedKey}`);
    }

    assert.equal(CANVAS_NAVIGATION_ACTIONS.size, 10);
    for (const key of ["+", "=", "-", "_", "[", "]"]) {
      assert.ok(CANVAS_NAVIGATION_ACTIONS.has(key));
      assert.ok(documentedKeys.has(key));
    }
  });

  void it("includes non-empty Keyboard, Mouse & Touchpad, and Touch shortcut sections", () => {
    assert.deepEqual(
      SHORTCUT_SECTIONS.map(section => section.title),
      ["Keyboard", "Mouse & Touchpad", "Touch"],
    );
    for (const section of SHORTCUT_SECTIONS) {
      assert.ok(section.entries.length > 0);
      for (const entry of section.entries) {
        assert.ok(entry.keys.length > 0);
        assert.ok(entry.description.length > 0);
      }
    }
  });
});
