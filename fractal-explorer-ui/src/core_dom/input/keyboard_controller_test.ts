import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { initializeKeyboardController, isResetViewShortcut } from "./keyboard_controller.ts";

void describe("isResetViewShortcut", () => {
  void it("matches unmodified R anywhere outside text inputs and Home outside settings controls", () => {
    assert.equal(
      isResetViewShortcut({
        key: "r",
        hasModifier: false,
        repeat: false,
        targetTagName: undefined,
      }),
      true,
    );
    assert.equal(
      isResetViewShortcut({
        key: "R",
        hasModifier: false,
        repeat: false,
        targetTagName: "BODY",
      }),
      true,
    );
    assert.equal(
      isResetViewShortcut({
        key: "r",
        hasModifier: false,
        repeat: false,
        targetTagName: "BUTTON",
        isInsidePanel: true,
      }),
      true,
    );
    assert.equal(
      isResetViewShortcut({
        key: "Home",
        hasModifier: false,
        repeat: false,
        targetTagName: "BODY",
      }),
      true,
    );
    assert.equal(
      isResetViewShortcut({
        key: "Escape",
        hasModifier: false,
        repeat: false,
        targetTagName: "BODY",
      }),
      false,
    );
  });

  void it("ignores modified, repeated, editable, TEXTAREA, and in-panel Home key events", () => {
    assert.equal(
      isResetViewShortcut({
        key: "r",
        hasModifier: true,
        repeat: false,
        targetTagName: "BODY",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key: "Home",
        hasModifier: true,
        repeat: false,
        targetTagName: "BODY",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key: "r",
        hasModifier: false,
        repeat: true,
        targetTagName: "BODY",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key: "r",
        hasModifier: false,
        repeat: false,
        targetTagName: "INPUT",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key: "Home",
        hasModifier: false,
        repeat: false,
        targetTagName: "SELECT",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key: "r",
        hasModifier: false,
        repeat: false,
        targetTagName: "TEXTAREA",
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key: "r",
        hasModifier: false,
        repeat: false,
        targetTagName: "DIV",
        isContentEditable: true,
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key: "Home",
        hasModifier: false,
        repeat: false,
        targetTagName: "DIV",
        isInsidePanel: true,
      }),
      false,
    );
    assert.equal(
      isResetViewShortcut({
        key: "Home",
        hasModifier: false,
        repeat: false,
        targetTagName: "BUTTON",
      }),
      false,
    );
  });

  void it("aborts keydown listener registration when disposed", () => {
    const target = globalThis as Record<string, unknown>;
    const previous = Object.getOwnPropertyDescriptor(target, "addEventListener");
    let activeCount = 0;
    Object.defineProperty(target, "addEventListener", {
      value: (_type: string, _listener: unknown, options?: AddEventListenerOptions): void => {
        activeCount += 1;
        options?.signal?.addEventListener("abort", () => {
          activeCount -= 1;
        });
      },
      configurable: true,
      writable: true,
    });
    try {
      const noopTransport: RenderTransport = {
        sendClientMessage: () => {},
        sendOverlayResize: () => {},
        sendIndicatorSettings: () => {},
      };
      const dispose = initializeKeyboardController(noopTransport);
      assert.equal(activeCount, 1);
      dispose();
      assert.equal(activeCount, 0);
    } finally {
      if (previous) {
        Object.defineProperty(target, "addEventListener", previous);
      } else {
        Reflect.deleteProperty(target, "addEventListener");
      }
    }
  });
});
