import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import { CLIENT_TRANSFORM_VIEW } from "../../../core_protocol/protocol_api.ts";
import {
  applyMessageToSpace,
  assertPointClose,
  createSimulatedSpace,
  makeWheelEvent,
  transformPoint,
  withControllerHarness,
} from "./testing/harness.ts";

interface PinchCase {
  readonly scale: number;
  readonly startMidX: number;
  readonly startMidY: number;
  readonly shiftX: number;
  readonly shiftY: number;
  readonly startAngle: number;
  readonly twist: number;
  readonly startDist: number;
  readonly endDist: number;
}

void describe("pointer_controller gestures", () => {
  void it("coalesces pointermove Pan and wheel Zoom per rAF and preserves gesture ordering", () => {
    withControllerHarness(2, {}, harness => {
      assert.equal(harness.listeners.size, 10);
      assert.equal(harness.globalListeners.size, 1);

      harness.emit("pointerdown", { pointerId: 1, button: 0, clientX: 10, clientY: 20 });
      harness.emit("pointermove", { pointerId: 1, clientX: 13, clientY: 25 });
      harness.emit("pointermove", { pointerId: 1, clientX: 18, clientY: 23 });
      assert.equal(harness.sent.length, 0);
      assert.equal(harness.pendingRafCount(), 1);

      // One rAF tick flushes the summed Pan delta ((3+5)*2 = 16, (5-2)*2 = 6).
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 16, dy: 6 } }]);

      // Wheel flushes pending Pan immediately, then coalesces mouse + touchpad wheel ticks per rAF.
      harness.emit("pointermove", { pointerId: 1, clientX: 20, clientY: 23 });
      harness.emit("wheel", makeWheelEvent({ deltaY: -100, clientX: 50, clientY: 60 }));
      assert.equal(harness.sent.length, 2);
      assert.equal(harness.pendingRafCount(), 1);

      harness.emit("wheel", makeWheelEvent({ deltaY: -15, pinch: true, clientX: 55, clientY: 65 }));
      assert.equal(harness.sent.length, 2);

      harness.flushNextRaf();
      assert.equal(harness.sent.length, 3);
      assert.deepEqual(harness.sent[1], { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 4, dy: 0 } });
      const wheelMessage = harness.sent[2];
      assert.ok(wheelMessage?.type === CLIENT_TRANSFORM_VIEW);
      assert.equal(wheelMessage.pan, undefined);
      assert.ok(wheelMessage.anchored);
      assert.equal(wheelMessage.anchored.anchorX, 110);
      assert.equal(wheelMessage.anchored.anchorY, 130);
      assert.ok(Math.abs((wheelMessage.anchored.logScale ?? 0) - 0.25) < 1e-12);
      assert.equal(wheelMessage.anchored.deltaRotation, undefined);

      // Opposite wheel ticks cancelling to zero emit nothing on rAF.
      harness.sent.length = 0;
      harness.emit("wheel", makeWheelEvent({ deltaY: -100, clientX: 50, clientY: 60 }));
      harness.emit("wheel", makeWheelEvent({ deltaY: 100, clientX: 50, clientY: 60 }));
      harness.flushNextRaf();
      assert.equal(harness.sent.length, 0);

      // Pointerup flushes trailing Pan immediately.
      harness.emit("pointermove", { pointerId: 1, clientX: 21, clientY: 24 });
      harness.emit("pointerup", { pointerId: 1 });
      assert.deepEqual(harness.sent.at(-1), { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 2, dy: 2 } });

      // Safari gesture events on the stage must call preventDefault to block native page zoom.
      let gesturePrevented = 0;
      const gestureEvent = {
        preventDefault: (): void => {
          gesturePrevented += 1;
        },
      };
      harness.emit("gesturestart", gestureEvent);
      harness.emit("gesturechange", gestureEvent);
      assert.equal(gesturePrevented, 2);

      // Dispose cancels pending rAF, removes marquee element, and unregisters all listeners.
      harness.emit("pointerdown", { pointerId: 2, button: 0, clientX: 0, clientY: 0 });
      harness.emit("pointermove", { pointerId: 2, clientX: 5, clientY: 5 });
      assert.equal(harness.pendingRafCount(), 1);
      harness.dispose();
      assert.equal(harness.pendingRafCount(), 0);
      assert.equal(harness.listeners.size, 0);
      assert.equal(harness.globalListeners.size, 0);
      assert.equal(harness.marqueeElement.removed, true);
    });
  });

  void it("coalesces two-finger pinch pan, zoom, and rotation 1:1 in a single TransformView", () => {
    withControllerHarness(2, {}, harness => {
      harness.emit("pointerdown", {
        pointerId: 10,
        pointerType: "touch",
        button: 0,
        clientX: 100,
        clientY: 100,
        timeStamp: 10,
      });
      harness.emit("pointerdown", {
        pointerId: 20,
        pointerType: "touch",
        button: 0,
        clientX: 200,
        clientY: 100,
        timeStamp: 15,
      });

      // Spread to 2x distance, shift midpoint by (+20, -15), AND twist +30 degrees clockwise.
      const angle = Math.PI / 6;
      const armX = 100 * Math.cos(angle);
      const armY = 100 * Math.sin(angle);
      const leftEndX = 170 - armX;
      const leftEndY = 85 - armY;
      const rightEndX = 170 + armX;
      const rightEndY = 85 + armY;
      harness.emit("pointermove", {
        pointerId: 10,
        pointerType: "touch",
        clientX: leftEndX,
        clientY: leftEndY,
        timeStamp: 30,
      });
      harness.emit("pointermove", {
        pointerId: 20,
        pointerType: "touch",
        clientX: rightEndX,
        clientY: rightEndY,
        timeStamp: 35,
      });
      harness.flushNextRaf();

      const transform = harness.sent[0];
      assert.ok(transform?.type === CLIENT_TRANSFORM_VIEW);
      assert.ok(transform.pan && transform.anchored);
      assert.ok(Math.abs(transform.pan.dx - 40) < 1e-12);
      assert.ok(Math.abs(transform.pan.dy + 30) < 1e-12);
      assert.ok(Math.abs((transform.anchored.logScale ?? 0) - Math.LN2) < 1e-12);
      assert.ok(Math.abs((transform.anchored.deltaRotation ?? 0) - angle) < 1e-12);

      const space = createSimulatedSpace(-2, 2, 0.005, 0);
      const startLeft = transformPoint(space, 200, 200);
      const startRight = transformPoint(space, 400, 200);
      applyMessageToSpace(space, transform);
      assert.ok(Math.abs(space.scaleInv - 0.0025) < 1e-12);
      assert.ok(Math.abs(space.rotation - angle) < 1e-12);
      assertPointClose(transformPoint(space, leftEndX * 2, leftEndY * 2), startLeft);
      assertPointClose(transformPoint(space, rightEndX * 2, rightEndY * 2), startRight);

      // Parallel two-finger drag emits only Pan (omitting `anchored`).
      harness.sent.length = 0;
      harness.emit("pointermove", {
        pointerId: 10,
        pointerType: "touch",
        clientX: leftEndX + 10,
        clientY: leftEndY + 10,
        timeStamp: 50,
      });
      harness.emit("pointermove", {
        pointerId: 20,
        pointerType: "touch",
        clientX: rightEndX + 10,
        clientY: rightEndY + 10,
        timeStamp: 55,
      });
      harness.flushNextRaf();
      const parallel = harness.sent[0];
      assert.ok(parallel?.type === CLIENT_TRANSFORM_VIEW);
      assert.ok(parallel.pan);
      assert.ok(Math.abs(parallel.pan.dx - 20) < 1e-12 && Math.abs(parallel.pan.dy - 20) < 1e-12);
      assert.equal(parallel.anchored, undefined);
    });
  });

  void it("supports Ctrl+Drag center-anchored rotation and suppresses only Ctrl+Click contextmenu", () => {
    withControllerHarness(2, { left: 40, top: 20, width: 800, height: 600 }, harness => {
      // Physical right-click (`ctrlKey: false`) leaves contextmenu untouched; macOS Ctrl+Click
      // (`ctrlKey: true`) calls preventDefault.
      let rightClickPrevented = 0;
      harness.emit("contextmenu", {
        ctrlKey: false,
        preventDefault: (): void => {
          rightClickPrevented += 1;
        },
      });
      let controlClickPrevented = 0;
      harness.emit("contextmenu", {
        ctrlKey: true,
        preventDefault: (): void => {
          controlClickPrevented += 1;
        },
      });
      assert.equal(rightClickPrevented, 0);
      assert.equal(controlClickPrevented, 1);

      // Stage center in client coordinates: (40 + 400, 20 + 300) = (440, 320).
      // Drag clockwise from 3 o'clock (540, 320) -> 4:30 -> 6 o'clock (440, 420) in one rAF.
      const diagonal = 100 * Math.SQRT1_2;
      harness.emit("pointerdown", {
        pointerId: 11,
        button: 0,
        ctrlKey: true,
        clientX: 540,
        clientY: 320,
      });
      harness.emit("pointermove", {
        pointerId: 11,
        clientX: 440 + diagonal,
        clientY: 320 + diagonal,
      });
      harness.emit("pointermove", { pointerId: 11, clientX: 440, clientY: 420 });

      // Second pointer and wheel are ignored while Ctrl+Drag rotation is active.
      harness.emit("pointerdown", { pointerId: 12, button: 0, clientX: 500, clientY: 320 });
      assert.deepEqual(harness.capturedPointers, [11]);
      harness.emit("wheel", makeWheelEvent({ deltaY: -120, clientX: 500, clientY: 320 }));
      assert.equal(harness.sent.length, 0);
      assert.equal(harness.pendingRafCount(), 1);

      harness.flushNextRaf();
      const rotated = harness.sent[0];
      assert.ok(rotated?.type === CLIENT_TRANSFORM_VIEW);
      assert.equal(rotated.pan, undefined);
      assert.ok(rotated.anchored);
      assert.equal(rotated.anchored.anchorX, 800);
      assert.equal(rotated.anchored.anchorY, 600);
      assert.equal(rotated.anchored.logScale, undefined);
      assert.ok(Math.abs((rotated.anchored.deltaRotation ?? 0) - Math.PI / 2) < 1e-12);

      // Verify grabbed complex point at 3 o'clock tracks the cursor 1:1 to 6 o'clock.
      const space = createSimulatedSpace(-2, 2, 0.0025, 0);
      const centerBefore = transformPoint(space, 800, 600);
      const grabbedBefore = transformPoint(space, 1_000, 600);
      applyMessageToSpace(space, rotated);
      assertPointClose(transformPoint(space, 800, 600), centerBefore);
      assertPointClose(transformPoint(space, 800, 800), grabbedBefore);

      // Opposite twists cancelling to zero emit nothing on rAF, and pointerup flushes trailing delta.
      harness.sent.length = 0;
      harness.emit("pointermove", {
        pointerId: 11,
        clientX: 440 - diagonal,
        clientY: 320 + diagonal,
      });
      harness.emit("pointermove", { pointerId: 11, clientX: 440, clientY: 420 });
      harness.flushNextRaf();
      assert.equal(harness.sent.length, 0);

      harness.emit("pointermove", { pointerId: 11, clientX: 340, clientY: 320 });
      harness.emit("pointerup", { pointerId: 11 });
      const trailing = harness.sent[0];
      assert.ok(trailing?.type === CLIENT_TRANSFORM_VIEW && trailing.anchored);
      assert.ok(Math.abs((trailing.anchored.deltaRotation ?? 0) - Math.PI / 2) < 1e-12);

      // Simultaneous Shift+Ctrl chord is ignored cleanly.
      harness.sent.length = 0;
      harness.emit("pointerdown", {
        pointerId: 13,
        button: 0,
        shiftKey: true,
        ctrlKey: true,
        clientX: 540,
        clientY: 320,
      });
      assert.deepEqual(harness.capturedPointers, [11]);
    });
  });

  void it("hands off cleanly across 1->2->1 fingers, ignores a 3rd pointer, and guards zero distance", () => {
    withControllerHarness(1, {}, harness => {
      harness.emit("pointerdown", {
        pointerId: 1,
        pointerType: "touch",
        button: 0,
        clientX: 10,
        clientY: 20,
        timeStamp: 10,
      });
      harness.emit("pointermove", {
        pointerId: 1,
        pointerType: "touch",
        clientX: 25,
        clientY: 30,
        timeStamp: 20,
      });
      harness.emit("pointerdown", {
        pointerId: 2,
        pointerType: "touch",
        button: 0,
        clientX: 125,
        clientY: 30,
        timeStamp: 30,
      });
      assert.deepEqual(
        [...harness.sent],
        [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 15, dy: 10 } }],
      );

      // Accidental 3rd finger must neither be captured nor disrupt active pinch tracking.
      harness.emit("pointerdown", {
        pointerId: 3,
        pointerType: "touch",
        button: 0,
        clientX: 400,
        clientY: 400,
        timeStamp: 40,
      });
      assert.deepEqual(harness.capturedPointers, [1, 2]);
      harness.emit("pointermove", {
        pointerId: 3,
        pointerType: "touch",
        clientX: 450,
        clientY: 450,
        timeStamp: 45,
      });
      assert.equal(harness.pendingRafCount(), 0);

      // Lift finger 2 before rAF: trailing pinch flushes atomically, then finger 1 pans smoothly.
      harness.sent.length = 0;
      harness.emit("pointermove", {
        pointerId: 2,
        pointerType: "touch",
        clientX: 145,
        clientY: 30,
        timeStamp: 50,
      });
      harness.emit("pointercancel", { pointerId: 2, pointerType: "touch", timeStamp: 55 });
      const pinchCommand = harness.sent[0];
      assert.ok(
        pinchCommand?.type === CLIENT_TRANSFORM_VIEW
          && pinchCommand.pan?.dx === 10
          && (pinchCommand.anchored?.logScale ?? 0) > 0
          && pinchCommand.anchored?.deltaRotation === undefined,
      );

      harness.sent.length = 0;
      harness.emit("pointermove", {
        pointerId: 1,
        pointerType: "touch",
        clientX: 30,
        clientY: 38,
        timeStamp: 60,
      });
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 5, dy: 8 } }]);

      // Pinching two fingers to identical coordinates emits midpoint pan without anchored fields.
      harness.sent.length = 0;
      harness.emit("pointerdown", {
        pointerId: 4,
        pointerType: "touch",
        button: 0,
        clientX: 50,
        clientY: 38,
        timeStamp: 70,
      });
      harness.emit("pointermove", {
        pointerId: 4,
        pointerType: "touch",
        clientX: 30,
        clientY: 38,
        timeStamp: 80,
      });
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: -10, dy: 0 } }]);

      // Wheel events arriving during an active two-finger pinch are ignored and never leak a
      // delayed zoom after fingers lift.
      harness.sent.length = 0;
      let wheelPrevented = 0;
      harness.emit("wheel", {
        ...makeWheelEvent({ deltaY: -120, clientX: 80, clientY: 90 }),
        preventDefault: (): void => {
          wheelPrevented += 1;
        },
      });
      assert.equal(wheelPrevented, 1);
      assert.equal(harness.pendingRafCount(), 0);
      assert.equal(harness.sent.length, 0);

      harness.emit("pointerup", {
        pointerId: 4,
        pointerType: "touch",
        clientX: 30,
        clientY: 38,
        timeStamp: 90,
      });
      harness.emit("pointermove", {
        pointerId: 1,
        pointerType: "touch",
        clientX: 34,
        clientY: 40,
        timeStamp: 100,
      });
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 4, dy: 2 } }]);
    });
  });

  void it("preserves two-finger anchoring laws across arbitrary pinch-and-twist gestures", () => {
    fc.assert(
      fc.property(
        fc.record({
          scale: fc.double({ min: 0.5, max: 4, noNaN: true }),
          startMidX: fc.double({ min: 100, max: 1_000, noNaN: true }),
          startMidY: fc.double({ min: 100, max: 1_000, noNaN: true }),
          shiftX: fc.double({ min: -200, max: 200, noNaN: true }),
          shiftY: fc.double({ min: -200, max: 200, noNaN: true }),
          startAngle: fc.double({ min: -Math.PI, max: Math.PI, noNaN: true }),
          twist: fc.double({ min: -Math.PI * 0.9, max: Math.PI * 0.9, noNaN: true }),
          startDist: fc.double({ min: 2, max: 500, noNaN: true }),
          endDist: fc.double({ min: 2, max: 500, noNaN: true }),
        }),
        assertPinchGestureInvariants,
      ),
      { numRuns: 100 },
    );
  });
});

function assertPinchGestureInvariants(sample: PinchCase): void {
  const halfStartX = 0.5 * sample.startDist * Math.cos(sample.startAngle);
  const halfStartY = 0.5 * sample.startDist * Math.sin(sample.startAngle);
  const startFirstX = sample.startMidX - halfStartX;
  const startFirstY = sample.startMidY - halfStartY;
  const startSecondX = sample.startMidX + halfStartX;
  const startSecondY = sample.startMidY + halfStartY;

  const endAngle = sample.startAngle + sample.twist;
  const endMidX = sample.startMidX + sample.shiftX;
  const endMidY = sample.startMidY + sample.shiftY;
  const halfEndX = 0.5 * sample.endDist * Math.cos(endAngle);
  const halfEndY = 0.5 * sample.endDist * Math.sin(endAngle);
  const endFirstX = endMidX - halfEndX;
  const endFirstY = endMidY - halfEndY;
  const endSecondX = endMidX + halfEndX;
  const endSecondY = endMidY + halfEndY;

  withControllerHarness(sample.scale, {}, harness => {
    harness.emit("pointerdown", {
      pointerId: 1,
      pointerType: "touch",
      button: 0,
      clientX: startFirstX,
      clientY: startFirstY,
      timeStamp: 10,
    });
    harness.emit("pointerdown", {
      pointerId: 2,
      pointerType: "touch",
      button: 0,
      clientX: startSecondX,
      clientY: startSecondY,
      timeStamp: 15,
    });
    harness.emit("pointermove", {
      pointerId: 1,
      pointerType: "touch",
      clientX: endFirstX,
      clientY: endFirstY,
      timeStamp: 30,
    });
    harness.emit("pointermove", {
      pointerId: 2,
      pointerType: "touch",
      clientX: endSecondX,
      clientY: endSecondY,
      timeStamp: 35,
    });

    const maxTravel = Math.max(
      Math.hypot(endFirstX - startFirstX, endFirstY - startFirstY),
      Math.hypot(endSecondX - startSecondX, endSecondY - startSecondY),
    );
    if (maxTravel <= 5) {
      assert.equal(harness.pendingRafCount(), 0);
      assert.equal(harness.sent.length, 0);
      return;
    }

    harness.flushNextRaf();
    assert.ok(harness.sent.length <= 1);

    const space = createSimulatedSpace(-2, 2, 0.005, 0.4);
    const beforeFirst = transformPoint(
      space,
      startFirstX * sample.scale,
      startFirstY * sample.scale,
    );
    const beforeSecond = transformPoint(
      space,
      startSecondX * sample.scale,
      startSecondY * sample.scale,
    );
    for (const message of harness.sent) {
      applyMessageToSpace(space, message);
    }

    const expectedScale =
      0.005 * Math.exp(-Math.max(-10, Math.min(10, Math.log(sample.endDist / sample.startDist))));
    assert.ok(Math.abs(space.scaleInv - expectedScale) <= 1e-11 * expectedScale);
    assertPointClose(
      transformPoint(space, endFirstX * sample.scale, endFirstY * sample.scale),
      beforeFirst,
      1e-10,
    );
    assertPointClose(
      transformPoint(space, endSecondX * sample.scale, endSecondY * sample.scale),
      beforeSecond,
      1e-10,
    );
  });
}
