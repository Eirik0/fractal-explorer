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

      // Sub-threshold drags (< 8 px) stay hidden instead of flashing and canceling on release.
      harness.emit("pointermove", { pointerId: 7, clientX: 105, clientY: 104 });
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

  void it("supports touch double-tap 2x zoom, two-finger tap 0.5x zoom, and touch pan slop across post-up lostpointercapture", () => {
    withControllerHarness(2, { left: 40, top: 20, width: 800, height: 600 }, harness => {
      // Tap 1 with 3 px finger jitter (within 5 px touch pan slop) emits zero pan, and the
      // browser's normal post-pointerup lostpointercapture must not erase Tap 1 state.
      harness.emit("pointerdown", {
        pointerId: 1,
        pointerType: "touch",
        button: 0,
        clientX: 140,
        clientY: 120,
        timeStamp: 100,
      });
      harness.emit("pointermove", {
        pointerId: 1,
        pointerType: "touch",
        clientX: 143,
        clientY: 121,
        timeStamp: 120,
      });
      assert.equal(harness.pendingRafCount(), 0);
      harness.emit("pointerup", {
        pointerId: 1,
        pointerType: "touch",
        clientX: 143,
        clientY: 121,
        timeStamp: 150,
      });
      harness.emit("lostpointercapture", { pointerId: 1, pointerType: "touch" });
      assert.equal(harness.sent.length, 0);

      // Tap 2 within 300 ms zooms in 2x anchored at Tap 2 stage coordinates (105, 102) * scale 2.
      harness.emit("pointerdown", {
        pointerId: 2,
        pointerType: "touch",
        button: 0,
        clientX: 145,
        clientY: 122,
        timeStamp: 240,
      });
      harness.emit("pointerup", {
        pointerId: 2,
        pointerType: "touch",
        clientX: 145,
        clientY: 122,
        timeStamp: 290,
      });
      // Synthesized browser dblclick immediately after touch tap 2 must not trigger a 4x double-zoom.
      let syntheticDblClickPrevented = false;
      harness.emit(
        "dblclick",
        makeDoubleClickEvent({ clientX: 145, clientY: 122 }, () => {
          syntheticDblClickPrevented = true;
        }),
      );
      assert.equal(syntheticDblClickPrevented, false);
      assert.deepEqual(harness.sent, [
        {
          type: CLIENT_TRANSFORM_VIEW,
          anchored: { anchorX: 210, anchorY: 204, logScale: Math.LN2 },
        },
      ]);

      // Two-finger single tap with 3 px finger jitter emits zero spurious pinch and zooms out 0.5x.
      harness.sent.length = 0;
      harness.emit("pointerdown", {
        pointerId: 3,
        pointerType: "touch",
        button: 0,
        clientX: 140,
        clientY: 120,
        timeStamp: 1000,
      });
      harness.emit("pointerdown", {
        pointerId: 4,
        pointerType: "touch",
        button: 0,
        clientX: 340,
        clientY: 220,
        timeStamp: 1020,
      });
      harness.emit("pointermove", {
        pointerId: 3,
        pointerType: "touch",
        clientX: 143,
        clientY: 120,
        timeStamp: 1050,
      });
      harness.emit("pointermove", {
        pointerId: 4,
        pointerType: "touch",
        clientX: 337,
        clientY: 220,
        timeStamp: 1060,
      });
      assert.equal(harness.pendingRafCount(), 0);
      harness.emit("pointerup", {
        pointerId: 3,
        pointerType: "touch",
        clientX: 143,
        clientY: 120,
        timeStamp: 1090,
      });
      harness.emit("pointerup", {
        pointerId: 4,
        pointerType: "touch",
        clientX: 337,
        clientY: 220,
        timeStamp: 1110,
      });
      assert.deepEqual(harness.sent, [
        {
          type: CLIENT_TRANSFORM_VIEW,
          anchored: { anchorX: 400, anchorY: 300, logScale: -Math.LN2 },
        },
      ]);

      // Touch pinch 1->2->1 handoff preserves surviving finger position without viewport teleport.
      harness.sent.length = 0;
      harness.emit("pointerdown", {
        pointerId: 10,
        pointerType: "touch",
        button: 0,
        clientX: 140,
        clientY: 120,
        timeStamp: 1500,
      });
      harness.emit("pointerdown", {
        pointerId: 11,
        pointerType: "touch",
        button: 0,
        clientX: 240,
        clientY: 120,
        timeStamp: 1510,
      });
      harness.emit("pointermove", {
        pointerId: 10,
        pointerType: "touch",
        clientX: 90,
        clientY: 120,
        timeStamp: 1540,
      });
      harness.emit("pointermove", {
        pointerId: 11,
        pointerType: "touch",
        clientX: 290,
        clientY: 120,
        timeStamp: 1550,
      });
      harness.flushNextRaf();
      harness.sent.length = 0;
      harness.emit("pointerup", {
        pointerId: 11,
        pointerType: "touch",
        clientX: 290,
        clientY: 120,
        timeStamp: 1580,
      });
      harness.emit("pointermove", {
        pointerId: 10,
        pointerType: "touch",
        clientX: 91,
        clientY: 120,
        timeStamp: 1600,
      });
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 2, dy: 0 } }]);
      harness.emit("pointerup", {
        pointerId: 10,
        pointerType: "touch",
        clientX: 91,
        clientY: 120,
        timeStamp: 1620,
      });

      // Single-finger touch drag past 5 px pan slop pans from touch origin cleanly without tapping.
      harness.sent.length = 0;
      harness.emit("pointerdown", {
        pointerId: 5,
        pointerType: "touch",
        button: 0,
        clientX: 140,
        clientY: 120,
        timeStamp: 2000,
      });
      harness.emit("pointermove", {
        pointerId: 5,
        pointerType: "touch",
        clientX: 152,
        clientY: 120,
        timeStamp: 2040,
      });
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 24, dy: 0 } }]);
      harness.emit("pointerup", {
        pointerId: 5,
        pointerType: "touch",
        clientX: 152,
        clientY: 120,
        timeStamp: 2060,
      });
      assert.equal(harness.sent.length, 1);

      // Mouse pointerup sequences never trigger touch double-tap (desktop uses native dblclick).
      harness.sent.length = 0;
      harness.emit("pointerdown", {
        pointerId: 6,
        pointerType: "mouse",
        button: 0,
        clientX: 140,
        clientY: 120,
        timeStamp: 3000,
      });
      harness.emit("pointerup", {
        pointerId: 6,
        pointerType: "mouse",
        clientX: 140,
        clientY: 120,
        timeStamp: 3020,
      });
      harness.emit("pointerdown", {
        pointerId: 6,
        pointerType: "mouse",
        button: 0,
        clientX: 140,
        clientY: 120,
        timeStamp: 3080,
      });
      harness.emit("pointerup", {
        pointerId: 6,
        pointerType: "mouse",
        clientX: 140,
        clientY: 120,
        timeStamp: 3100,
      });
      assert.equal(harness.sent.length, 0);
    });
  });
});
