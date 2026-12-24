import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { CLIENT_TRANSFORM_VIEW } from "../../../core_protocol/protocol_api.ts";
import {
  applyMessageToSpace,
  assertPointClose,
  createSimulatedSpace,
  makeWheelEvent,
  transformPoint,
  withControllerHarness,
} from "./testing/harness.ts";

function makeDoubleClickEvent(
  overrides: {
    readonly clientX: number;
    readonly clientY: number;
    readonly altKey?: boolean;
    readonly controlKey?: boolean;
    readonly shiftKey?: boolean;
  },
  onPrevent: () => void,
) {
  return {
    button: 0,
    altKey: overrides.altKey ?? false,
    ctrlKey: overrides.controlKey ?? false,
    metaKey: false,
    shiftKey: overrides.shiftKey ?? false,
    clientX: overrides.clientX,
    clientY: overrides.clientY,
    preventDefault: onPrevent,
  };
}

void describe("pointer_controller marquee and double-click", () => {
  void it("supports double-click 2x zoom in and Alt+dblclick 0.5x zoom out with stage offsets", () => {
    withControllerHarness(2, { left: 40, top: 20, width: 800, height: 600 }, harness => {
      let prevented = 0;

      const onPrevent = (): void => {
        prevented += 1;
      };

      harness.emit("dblclick", makeDoubleClickEvent({ clientX: 140, clientY: 120 }, onPrevent));
      harness.emit(
        "dblclick",
        makeDoubleClickEvent({ clientX: 240, clientY: 220, altKey: true }, onPrevent),
      );
      harness.emit(
        "dblclick",
        makeDoubleClickEvent({ clientX: 140, clientY: 120, controlKey: true }, onPrevent),
      );
      harness.emit(
        "dblclick",
        makeDoubleClickEvent({ clientX: 140, clientY: 120, shiftKey: true }, onPrevent),
      );

      assert.equal(prevented, 2);
      assert.deepEqual(harness.sent, [
        {
          type: CLIENT_TRANSFORM_VIEW,
          anchored: { anchorX: 200, anchorY: 200, logScale: Math.LN2 },
        },
        {
          type: CLIENT_TRANSFORM_VIEW,
          anchored: { anchorX: 400, anchorY: 400, logScale: -Math.LN2 },
        },
      ]);
    });
  });

  void it("renders a dual Shift+Drag marquee overlay and zooms prediction corners onto the viewport under rotation", () => {
    withControllerHarness(2, { width: 800, height: 600 }, harness => {
      assert.equal(harness.marqueeElement.classList.has("hidden"), true);
      harness.emit("pointerdown", {
        pointerId: 7,
        button: 0,
        shiftKey: true,
        clientX: 100,
        clientY: 100,
      });
      assert.equal(harness.marqueeElement.classList.has("hidden"), true);

      harness.emit("pointermove", { pointerId: 7, clientX: 300, clientY: 200 });
      assert.equal(harness.marqueeElement.classList.has("hidden"), false);
      assert.equal(harness.marqueeElement.styleProperties.get("--marquee-selection-left"), "100px");
      assert.equal(harness.marqueeElement.styleProperties.get("--marquee-frame-top"), "75px");
      assert.equal(harness.marqueeElement.styleProperties.get("--marquee-frame-height"), "150px");

      // Wheel during an active marquee is ignored.
      harness.emit("wheel", makeWheelEvent({ deltaY: -120, clientX: 200, clientY: 150 }));
      assert.equal(harness.pendingRafCount(), 0);

      harness.emit("pointerup", { pointerId: 7, clientX: 300, clientY: 200 });
      assert.equal(harness.marqueeElement.classList.has("hidden"), true);
      const command = harness.sent[0];
      assert.ok(command?.type === CLIENT_TRANSFORM_VIEW);

      // Verify all 4 prediction-frame corners map onto exact viewport corners (upright + rotated).
      for (const initialRotation of [0, 0.73]) {
        const space = createSimulatedSpace(-2, 2, 0.0025, initialRotation);
        const topLeftBefore = transformPoint(space, 200, 150);
        const topRightBefore = transformPoint(space, 600, 150);
        const bottomLeftBefore = transformPoint(space, 200, 450);
        const bottomRightBefore = transformPoint(space, 600, 450);

        applyMessageToSpace(space, command);
        assertPointClose(transformPoint(space, 0, 0), topLeftBefore);
        assertPointClose(transformPoint(space, 1_600, 0), topRightBefore);
        assertPointClose(transformPoint(space, 0, 1_200), bottomLeftBefore);
        assertPointClose(transformPoint(space, 1_600, 1_200), bottomRightBefore);
      }

      // Escape and pointercancel abort marquee without zooming.
      harness.sent.length = 0;
      harness.emit("pointerdown", {
        pointerId: 8,
        button: 0,
        shiftKey: true,
        clientX: 100,
        clientY: 100,
      });
      harness.emit("pointermove", { pointerId: 8, clientX: 300, clientY: 250 });
      let escapePrevented = false;
      harness.emitGlobal("keydown", {
        key: "Escape",
        preventDefault: (): void => {
          escapePrevented = true;
        },
      });
      assert.equal(escapePrevented, true);
      assert.equal(harness.marqueeElement.classList.has("hidden"), true);
      harness.emit("pointerup", { pointerId: 8, clientX: 300, clientY: 250 });

      harness.emit("pointerdown", {
        pointerId: 9,
        button: 0,
        shiftKey: true,
        clientX: 100,
        clientY: 100,
      });
      harness.emit("pointermove", { pointerId: 9, clientX: 300, clientY: 250 });
      harness.emit("pointercancel", { pointerId: 9 });
      assert.equal(harness.marqueeElement.classList.has("hidden"), true);
      assert.equal(harness.sent.length, 0);
    });
  });
});
