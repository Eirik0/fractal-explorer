import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { TouchGestureController } from "./touch_gesture.ts";

void describe("TouchGestureController", () => {
  void it("recognizes double-tap 2x zoom in and two-finger single-tap 0.5x zoom out while suppressing tap jitter", () => {
    const touch = new TouchGestureController();

    // Tap 1 with 3.6 px jitter (<= 5 px slop) stays pending with zero pan emitted.
    touch.onTouchDown(1, { x: 100, y: 200 }, 10);
    assert.equal(touch.onTouchMove(1, { x: 103, y: 202 }), undefined);
    assert.equal(touch.onTouchUp(1, { x: 103, y: 202 }, 80), undefined);

    // Tap 2 within 300 ms and 32 px separation emits 2x zoom anchored at Tap 2.
    touch.onTouchDown(2, { x: 112, y: 208 }, 180);
    assert.deepEqual(touch.onTouchUp(2, { x: 115, y: 210 }, 240), {
      anchor: { x: 115, y: 210 },
      logScale: Math.LN2,
    });

    // Immediate 3rd tap starts a fresh sequence instead of double-triggering.
    touch.onTouchDown(3, { x: 115, y: 210 }, 310);
    assert.equal(touch.onTouchUp(3, { x: 115, y: 210 }, 350), undefined);

    // Tap farther than 32 px or > 300 ms does not pair with the previous tap.
    touch.onTouchDown(4, { x: 180, y: 210 }, 420);
    assert.equal(touch.onTouchUp(4, { x: 180, y: 210 }, 460), undefined);
    touch.onTouchDown(5, { x: 180, y: 210 }, 850);
    assert.equal(touch.onTouchUp(5, { x: 180, y: 210 }, 890), undefined);

    // Two-finger single tap with 3 px finger jitter stays pending (zero pinch emitted) and zooms out 0.5x.
    touch.onTouchDown(8, { x: 100, y: 100 }, 2000);
    touch.onTouchDown(9, { x: 200, y: 140 }, 2030);
    assert.equal(touch.onTouchMove(8, { x: 103, y: 100 }), undefined);
    assert.equal(touch.onTouchMove(9, { x: 197, y: 140 }), undefined);
    assert.equal(touch.onTouchUp(8, { x: 103, y: 100 }, 2120), undefined);
    assert.deepEqual(touch.onTouchUp(9, { x: 197, y: 140 }, 2150), {
      anchor: { x: 150, y: 120 },
      logScale: -Math.LN2,
    });
  });

  void it("disqualifies taps on drag, 3rd finger, dwell > 250 ms, or cancel without pan/tap overlap", () => {
    const touch = new TouchGestureController();

    // 7 px drag crosses 5 px slop -> enters pan immediately and never pairs as a tap.
    touch.onTouchDown(1, { x: 50, y: 50 }, 1000);
    assert.deepEqual(touch.onTouchMove(1, { x: 57, y: 50 }), { kind: "pan", dx: 7, dy: 0 });
    assert.equal(touch.onTouchUp(1, { x: 57, y: 50 }, 1040), undefined);
    touch.onTouchDown(2, { x: 57, y: 50 }, 1080);
    assert.equal(touch.onTouchUp(2, { x: 57, y: 50 }, 1110), undefined);

    // Dwell > 250 ms disqualifies tap.
    touch.onTouchDown(3, { x: 57, y: 50 }, 1200);
    assert.equal(touch.onTouchUp(3, { x: 57, y: 50 }, 1500), undefined);

    // 3rd finger disqualifies pending two-finger tap.
    touch.onTouchDown(4, { x: 100, y: 100 }, 2000);
    touch.onTouchDown(5, { x: 200, y: 100 }, 2010);
    touch.onExtraTouchDown();
    assert.equal(touch.onTouchUp(4, { x: 100, y: 100 }, 2050), undefined);
    assert.equal(touch.onTouchUp(5, { x: 200, y: 100 }, 2060), undefined);

    // cancelAll clears pending first-tap state cleanly.
    touch.onTouchDown(6, { x: 80, y: 80 }, 3000);
    assert.equal(touch.onTouchUp(6, { x: 80, y: 80 }, 3040), undefined);
    touch.cancelAll();
    touch.onTouchDown(7, { x: 80, y: 80 }, 3120);
    assert.equal(touch.onTouchUp(7, { x: 80, y: 80 }, 3150), undefined);
  });

  void it("transitions seamlessly across 1->2->1 touch pinch handoff without viewport teleport", () => {
    const touch = new TouchGestureController();

    // Finger 1 and finger 2 land, then spread past 5 px slop -> enters pinch and consumes atomic delta.
    touch.onTouchDown(1, { x: 100, y: 100 }, 10);
    touch.onTouchDown(2, { x: 200, y: 100 }, 20);
    assert.deepEqual(touch.onTouchMove(1, { x: 50, y: 100 }), { kind: "pinch" });
    assert.deepEqual(touch.onTouchMove(2, { x: 250, y: 100 }), { kind: "pinch" });
    const atomicPinch = touch.consumePinchDelta();
    assert.ok(atomicPinch);
    assert.equal(atomicPinch.panDx, 0);
    assert.equal(atomicPinch.panDy, 0);
    assert.ok(Math.abs(atomicPinch.logScale - Math.LN2) < 1e-12);
    assert.equal(atomicPinch.deltaRotation, 0);

    // Lifting finger 2 hands off directly to pan at finger 1's live position (50, 100);
    // the next 1 px move pans strictly 1 px (never jumping from pre-pinch origin (100, 100)).
    assert.equal(touch.onTouchUp(2, { x: 250, y: 100 }, 80), undefined);
    assert.deepEqual(touch.onTouchMove(1, { x: 51, y: 100 }), { kind: "pan", dx: 1, dy: 0 });

    // Re-adding a 2nd finger while panning enters pinch immediately and canceling finger 2 hands back to pan.
    touch.onTouchDown(3, { x: 151, y: 100 }, 100);
    assert.deepEqual(touch.onTouchMove(3, { x: 171, y: 100 }), { kind: "pinch" });
    const resumedPinch = touch.consumePinchDelta();
    assert.ok(resumedPinch && resumedPinch.logScale > 0);
    touch.onTouchCancel(3);
    assert.deepEqual(touch.onTouchMove(1, { x: 53, y: 102 }), { kind: "pan", dx: 2, dy: 2 });
    assert.equal(touch.onTouchUp(1, { x: 53, y: 102 }, 150), undefined);
    assert.equal(touch.hasActiveTouches, false);
  });

  void it("preserves valid pinch scale and rotation across a < 1 px single-finger crossing", () => {
    const touch = new TouchGestureController();
    touch.onTouchDown(1, { x: 100, y: 100 }, 10);
    touch.onTouchDown(2, { x: 200, y: 100 }, 20);

    // Finger 1 moves directly onto finger 2's coordinate (distance 0 < 1 px): consumes midpoint pan
    // while retaining prior valid separation (100 px) and angle (0 rad).
    assert.deepEqual(touch.onTouchMove(1, { x: 200, y: 100 }), { kind: "pinch" });
    const collapsed = touch.consumePinchDelta();
    assert.ok(collapsed);
    assert.equal(collapsed.panDx, 50);
    assert.equal(collapsed.panDy, 0);
    assert.equal(collapsed.logScale, 0);
    assert.equal(collapsed.deltaRotation, 0);

    // Finger 2 then moves to (200, 300) (200 px distance, +90 deg clockwise): recovers full 2x
    // zoom and +pi/2 rotation relative to the retained pre-crossing baseline.
    assert.deepEqual(touch.onTouchMove(2, { x: 200, y: 300 }), { kind: "pinch" });
    const recovered = touch.consumePinchDelta();
    assert.ok(recovered);
    assert.equal(recovered.panDx, 0);
    assert.equal(recovered.panDy, 100);
    assert.ok(Math.abs(recovered.logScale - Math.LN2) < 1e-12);
    assert.ok(Math.abs(recovered.deltaRotation - Math.PI / 2) < 1e-12);
  });
});
