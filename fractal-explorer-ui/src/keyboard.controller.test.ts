import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { isResetViewShortcut } from "./keyboard.controller.ts";

void describe("isResetViewShortcut", () => {
  void it("matches unmodified R anywhere outside text inputs and Home outside settings controls", () => {
    assert.equal(
      isResetViewShortcut({
        key_: "r",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: undefined,
      }),
      true,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "R",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "BODY",
      }),
      true,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "r",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "BUTTON",
        isInsidePanel_: true,
      }),
      true,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "Home",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "BODY",
      }),
      true,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "Escape",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "BODY",
      }),
      false,
    );
  });

  void it("ignores modified, repeated, editable, TEXTAREA, and in-panel Home key events", () => {
    assert.equal(
      isResetViewShortcut({
        key_: "r",
        hasModifier_: true,
        repeat_: false,
        targetTagName_: "BODY",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "Home",
        hasModifier_: true,
        repeat_: false,
        targetTagName_: "BODY",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "r",
        hasModifier_: false,
        repeat_: true,
        targetTagName_: "BODY",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "r",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "INPUT",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "Home",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "SELECT",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "r",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "TEXTAREA",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "r",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "DIV",
        isContentEditable_: true,
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "Home",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "DIV",
        isInsidePanel_: true,
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key_: "Home",
        hasModifier_: false,
        repeat_: false,
        targetTagName_: "BUTTON",
      }),
      false,
    );
  });
});
