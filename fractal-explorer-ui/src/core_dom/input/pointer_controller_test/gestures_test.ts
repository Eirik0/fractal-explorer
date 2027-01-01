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
  void it("emits pointermove Pan and wheel Zoom directly to worker transport with zero main-thread rAF hop", () => {
    withControllerHarness(2, {}, harness => {
      assert.equal(harness.listeners.size, 10);
      assert.equal(harness.globalListeners.size, 1);

      harness.emit("pointerdown", { pointerId: 1, button: 0, clientX: 10, clientY: 20 });
      harness.emit("pointermove", { pointerId: 1, clientX: 13, clientY: 25 });
      harness.emit("pointermove", { pointerId: 1, clientX: 18, clientY: 23 });
      assert.deepEqual(harness.sent, [
        { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 6, dy: 10 } },
        { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 10, dy: -4 } },
      ]);

      // Wheel events emit immediately for worker-side Sim+(2) coalescing.
      harness.sent.length = 0;
      harness.emit("pointermove", { pointerId: 1, clientX: 20, clientY: 23 });
      harness.emit("wheel", makeWheelEvent({ deltaY: -100, clientX: 50, clientY: 60 }));
      harness.emit("wheel", makeWheelEvent({ deltaY: -15, pinch: true, clientX: 55, clientY: 65 }));
      assert.equal(harness.sent.length, 3);
      assert.deepEqual(harness.sent[0], { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 4, dy: 0 } });
      const mouseWheel = harness.sent[1];
      const pinchWheel = harness.sent[2];
      assert.ok(mouseWheel?.type === CLIENT_TRANSFORM_VIEW && mouseWheel.anchored);
      assert.equal(mouseWheel.pan, undefined);
      assert.equal(mouseWheel.anchored.anchorX, 100);
      assert.equal(mouseWheel.anchored.anchorY, 120);
      assert.ok(Math.abs((mouseWheel.anchored.logScale ?? 0) - 0.1) < 1e-12);
      assert.ok(pinchWheel?.type === CLIENT_TRANSFORM_VIEW && pinchWheel.anchored);
      assert.equal(pinchWheel.anchored.anchorX, 110);
      assert.equal(pinchWheel.anchored.anchorY, 130);
      assert.ok(Math.abs((pinchWheel.anchored.logScale ?? 0) - 0.15) < 1e-12);

      // Zero-delta wheel and pointermove emit nothing.
      harness.sent.length = 0;
      harness.emit("wheel", makeWheelEvent({ deltaY: 0, clientX: 50, clientY: 60 }));
      harness.emit("pointermove", { pointerId: 1, clientX: 20, clientY: 23 });
      harness.emit("pointerup", { pointerId: 1 });
      assert.equal(harness.sent.length, 0);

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

      // Dispose removes marquee element and unregisters all listeners cleanly.
      harness.dispose();
      assert.equal(harness.listeners.size, 0);
      assert.equal(harness.globalListeners.size, 0);
      assert.equal(harness.marqueeElement.removed, true);
    });
  });

  void it("accumulates fractional HiDPI pan remainders into exact integer backing pixels with zero cumulative drift", () => {
    withControllerHarness(1.25, {}, harness => {
      harness.emit("pointerdown", { pointerId: 1, button: 0, clientX: 10, clientY: 20 });
      harness.emit("pointermove", { pointerId: 1, clientX: 11, clientY: 21 });
      harness.emit("pointermove", { pointerId: 1, clientX: 12, clientY: 22 });
      harness.emit("pointermove", { pointerId: 1, clientX: 13, clientY: 23 });
      harness.emit("pointermove", { pointerId: 1, clientX: 14, clientY: 24 });
      harness.emit("pointerup", { pointerId: 1 });

      assert.deepEqual(harness.sent, [
        { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 1, dy: 1 } },
        { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 1, dy: 1 } },
        { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 1, dy: 1 } },
        { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 2, dy: 2 } },
      ]);
    });
  });

  void it("clamps rapid wheel bursts to +-0.5 per animation frame without buffering latency", () => {
    withControllerHarness(2, {}, harness => {
      harness.emit("wheel", makeWheelEvent({ deltaY: -300, clientX: 50, clientY: 60 }));
      harness.emit("wheel", makeWheelEvent({ deltaY: -400, clientX: 50, clientY: 60 }));
      harness.emit("wheel", makeWheelEvent({ deltaY: -400, clientX: 50, clientY: 60 }));
      assert.equal(harness.sent.length, 2);
      const [first, second] = harness.sent;
      assert.ok(first?.type === CLIENT_TRANSFORM_VIEW && first.anchored);
      assert.ok(second?.type === CLIENT_TRANSFORM_VIEW && second.anchored);
      assert.ok(Math.abs((first.anchored.logScale ?? 0) - 0.3) < 1e-12);
      assert.ok(Math.abs((second.anchored.logScale ?? 0) - 0.2) < 1e-12);

      harness.flushRaf();
      harness.sent.length = 0;
      harness.emit("wheel", makeWheelEvent({ deltaY: -300, clientX: 50, clientY: 60 }));
      assert.equal(harness.sent.length, 1);
      const [afterReset] = harness.sent;
      assert.ok(afterReset?.type === CLIENT_TRANSFORM_VIEW && afterReset.anchored);
      assert.ok(Math.abs((afterReset.anchored.logScale ?? 0) - 0.3) < 1e-12);
    });
  });

  void it("emits two-finger pinch pan, zoom, and rotation preserving 1:1 finger anchoring", () => {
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
      // Coalesced across the synchronous multi-pointer frame: finger 1 alone emits nothing.
      assert.equal(harness.sent.length, 0);
      harness.emit("pointermove", {
        pointerId: 20,
        pointerType: "touch",
        clientX: rightEndX,
        clientY: rightEndY,
        timeStamp: 35,
      });
      harness.flushPinch();

      assert.equal(harness.sent.length, 1);
      const space = createSimulatedSpace(-2, 2, 0.005, 0);
      const startLeft = transformPoint(space, 200, 200);
      const startRight = transformPoint(space, 400, 200);
      for (const transform of harness.sent) {
        applyMessageToSpace(space, transform);
      }
      assert.ok(Math.abs(space.scaleInv - 0.0025) < 1e-12);
      assert.ok(Math.abs(space.rotation - angle) < 1e-12);
      assertPointClose(transformPoint(space, leftEndX * 2, leftEndY * 2), startLeft);
      assertPointClose(transformPoint(space, rightEndX * 2, rightEndY * 2), startRight);

      // Parallel two-finger drag coalesces to ONE pure integer pan with zero phantom anchored
      // zoom/rotation (preserving backend SafeImage pan-shift).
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
      harness.flushPinch();
      assert.equal(harness.sent.length, 1);
      const [parallel] = harness.sent;
      assert.ok(parallel?.type === CLIENT_TRANSFORM_VIEW);
      assert.equal(parallel.anchored, undefined);
      assert.deepEqual(parallel.pan, { dx: 20, dy: 20 });
      const parallelLeftBefore = transformPoint(space, leftEndX * 2, leftEndY * 2);
      const parallelRightBefore = transformPoint(space, rightEndX * 2, rightEndY * 2);
      applyMessageToSpace(space, parallel);
      assert.ok(Math.abs(space.scaleInv - 0.0025) < 1e-12);
      assert.ok(Math.abs(space.rotation - angle) < 1e-12);
      assertPointClose(
        transformPoint(space, (leftEndX + 10) * 2, (leftEndY + 10) * 2),
        parallelLeftBefore,
      );
      assertPointClose(
        transformPoint(space, (rightEndX + 10) * 2, (rightEndY + 10) * 2),
        parallelRightBefore,
      );
    });
  });

  void it("supports Ctrl+Drag center-anchored rotation and suppresses only Ctrl+Click contextmenu", () => {
    withControllerHarness(2, { left: 40, top: 20, width: 800, height: 600 }, harness => {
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
      // Drag clockwise from 3 o'clock (540, 320) -> 4:30 -> 6 o'clock (440, 420).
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
      assert.equal(harness.sent.length, 2);

      // Verify grabbed complex point at 3 o'clock tracks the cursor 1:1 to 6 o'clock.
      const space = createSimulatedSpace(-2, 2, 0.0025, 0);
      const centerBefore = transformPoint(space, 800, 600);
      const grabbedBefore = transformPoint(space, 1_000, 600);
      for (const rotated of harness.sent) {
        assert.ok(rotated.type === CLIENT_TRANSFORM_VIEW && rotated.anchored);
        assert.equal(rotated.pan, undefined);
        assert.equal(rotated.anchored.anchorX, 800);
        assert.equal(rotated.anchored.anchorY, 600);
        assert.equal(rotated.anchored.logScale, undefined);
        applyMessageToSpace(space, rotated);
      }
      assert.ok(Math.abs(space.rotation - Math.PI / 2) < 1e-12);
      assertPointClose(transformPoint(space, 800, 600), centerBefore);
      assertPointClose(transformPoint(space, 800, 800), grabbedBefore);

      // Continuing to 9 o'clock rotates another +90 deg and pointerup ends drag cleanly.
      harness.sent.length = 0;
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
      harness.sent.length = 0;
      harness.emit("pointermove", {
        pointerId: 3,
        pointerType: "touch",
        clientX: 450,
        clientY: 450,
        timeStamp: 45,
      });
      assert.equal(harness.sent.length, 0);

      // Lift finger 2 after pinch move: pinch emitted immediately, then finger 1 pans smoothly.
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
      harness.flushPinch();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: -10, dy: 0 } }]);

      // Wheel events arriving during an active two-finger pinch are ignored.
      harness.sent.length = 0;
      let wheelPrevented = 0;
      harness.emit("wheel", {
        ...makeWheelEvent({ deltaY: -120, clientX: 80, clientY: 90 }),
        preventDefault: (): void => {
          wheelPrevented += 1;
        },
      });
      assert.equal(wheelPrevented, 1);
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
    harness.flushPinch();

    const maxTravel = Math.max(
      Math.hypot(endFirstX - startFirstX, endFirstY - startFirstY),
      Math.hypot(endSecondX - startSecondX, endSecondY - startSecondY),
    );
    if (maxTravel <= 5) {
      assert.equal(harness.sent.length, 0);
      return;
    }

    assert.equal(harness.sent.length, 1);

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

    const [emitted] = harness.sent;
    assert.ok(emitted?.type === CLIENT_TRANSFORM_VIEW);
    const isPureParallelPan = emitted.anchored === undefined;
    const postRoundingVectorsMatch =
      endSecondX - endFirstX === startSecondX - startFirstX
      && endSecondY - endFirstY === startSecondY - startFirstY;
    if (postRoundingVectorsMatch) {
      assert.equal(isPureParallelPan, true);
    }
    const expectedScale =
      0.005 * Math.exp(-Math.max(-10, Math.min(10, Math.log(sample.endDist / sample.startDist))));
    assert.ok(Math.abs(space.scaleInv - expectedScale) <= 1e-11 * expectedScale);
    if (isPureParallelPan) {
      assert.ok(
        emitted.pan !== undefined
          && Number.isInteger(emitted.pan.dx)
          && Number.isInteger(emitted.pan.dy),
      );
    }
    // Pure parallel two-finger drags quantize to exact integer backing pixels (carrying < 1 px
    // remainder per axis in #panRemainderX/Y -> <= sqrt(2) * scaleInv under arbitrary rotation).
    const pointTolerance = isPureParallelPan ? space.scaleInv * Math.SQRT2 + 1e-10 : 1e-10;
    assertPointClose(
      transformPoint(space, endFirstX * sample.scale, endFirstY * sample.scale),
      beforeFirst,
      pointTolerance,
    );
    assertPointClose(
      transformPoint(space, endSecondX * sample.scale, endSecondY * sample.scale),
      beforeSecond,
      pointTolerance,
    );
  });
}
