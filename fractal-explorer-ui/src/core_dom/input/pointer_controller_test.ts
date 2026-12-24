import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import { CLIENT_TRANSFORM_VIEW, type ClientMessage } from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { type Viewport } from "../viewport.ts";
import {
  computePinchZoomFactor,
  computeWheelZoomFactor,
  initializePointerController,
} from "./pointer_controller.ts";

type EventListenerFn = (event: unknown) => void;

interface ControllerHarness {
  readonly listeners: Map<string, EventListenerFn>;
  readonly capturedPointers: number[];
  readonly sent: ClientMessage[];
  readonly emit: (type: string, event: unknown) => void;
  readonly pendingRafCount: () => number;
  readonly flushNextRaf: () => void;
  readonly dispose: () => void;
}

interface SimulatedSpace {
  originX: number;
  originY: number;
  scaleInv: number;
}

interface PinchCase {
  readonly scale: number;
  readonly startMidX: number;
  readonly startMidY: number;
  readonly shiftX: number;
  readonly shiftY: number;
  readonly angle: number;
  readonly startDist: number;
  readonly endDist: number;
  readonly thirdDist: number;
}

void describe("pointer_controller", () => {
  void it("converts pixel, line, and page wheel deltas to clamped log-scale zoom factors", () => {
    assert.equal(computeWheelZoomFactor(-120, 0, 900), 0.12);
    assert.equal(computeWheelZoomFactor(3, 1, 900), -0.096);
    assert.equal(computeWheelZoomFactor(-0.5, 2, 800), 0.4);
    assert.equal(computeWheelZoomFactor(-1, 2, 800), 0.5);
    assert.equal(computeWheelZoomFactor(1, 2, 800), -0.5);
    assert.equal(computeWheelZoomFactor(0, 0, 900), 0);
  });

  void it("maps pinch distance ratios to exact log-scale zoom factors and guards tiny distances", () => {
    assert.ok(Math.abs(computePinchZoomFactor(100, 200) - Math.LN2) < 1e-12);
    assert.ok(Math.abs(computePinchZoomFactor(200, 100) + Math.LN2) < 1e-12);
    assert.equal(computePinchZoomFactor(120, 120), 0);
    assert.equal(computePinchZoomFactor(0, 100), 0);
    assert.equal(computePinchZoomFactor(100, 0.5), 0);
  });

  void it("coalesces pointermove Pan deltas per rAF and flushes before wheel, pointerup, or dispose", () => {
    withControllerHarness(2, harness => {
      assert.equal(harness.listeners.size, 8);

      harness.emit("pointerdown", { pointerId: 1, button: 0, clientX: 10, clientY: 20 });
      harness.emit("pointermove", { pointerId: 1, clientX: 13, clientY: 25 });
      harness.emit("pointermove", { pointerId: 1, clientX: 18, clientY: 23 });
      assert.equal(harness.sent.length, 0);
      assert.equal(harness.pendingRafCount(), 1);

      // One rAF tick flushes the summed Pan delta ((3+5)*2 = 16, (5-2)*2 = 6).
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 16, dy: 6 } }]);

      // Wheel flushes any pending Pan delta immediately before sending Zoom.
      harness.emit("pointermove", { pointerId: 1, clientX: 20, clientY: 23 });
      assert.equal(harness.pendingRafCount(), 1);
      harness.emit("wheel", {
        preventDefault: () => {},
        deltaY: -100,
        deltaMode: 0,
        clientX: 50,
        clientY: 60,
      });
      assert.equal(harness.pendingRafCount(), 0);
      assert.deepEqual(harness.sent, [
        { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 16, dy: 6 } },
        { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 4, dy: 0 } },
        {
          type: CLIENT_TRANSFORM_VIEW,
          anchored: { anchorX: 100, anchorY: 120, logScale: 0.1 },
        },
      ]);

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

      // Dispose cancels any pending rAF and removes all listeners.
      harness.emit("pointerdown", { pointerId: 2, button: 0, clientX: 0, clientY: 0 });
      harness.emit("pointermove", { pointerId: 2, clientX: 5, clientY: 5 });
      assert.equal(harness.pendingRafCount(), 1);
      harness.dispose();
      assert.equal(harness.pendingRafCount(), 0);
      assert.equal(harness.listeners.size, 0);
    });
  });

  void it("coalesces two-finger pinch zoom and midpoint pan 1:1 in a single TransformView", () => {
    withControllerHarness(2, harness => {
      // Start two fingers at (100, 100) and (200, 100) -> mid (150, 100), dist 100.
      harness.emit("pointerdown", { pointerId: 10, button: 0, clientX: 100, clientY: 100 });
      harness.emit("pointerdown", { pointerId: 20, button: 0, clientX: 200, clientY: 100 });

      // Spread to 2x distance AND shift midpoint by (+20, -15) in separate pointermove events.
      // New positions: (70, 85) and (270, 85) -> mid (170, 85), dist 200.
      harness.emit("pointermove", { pointerId: 10, clientX: 70, clientY: 85 });
      harness.emit("pointermove", { pointerId: 20, clientX: 270, clientY: 85 });
      assert.equal(harness.sent.length, 0);
      assert.equal(harness.pendingRafCount(), 1);

      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [
        {
          type: CLIENT_TRANSFORM_VIEW,
          pan: { dx: 40, dy: -30 },
          anchored: { anchorX: 340, anchorY: 170, logScale: Math.LN2 },
        },
      ]);

      // Verify exact 1:1 complex-plane finger anchoring under CartesianSpace::translate/zoom.
      const space: SimulatedSpace = { originX: -2, originY: 2, scaleInv: 0.005 };
      const scale = 2;
      const startLeftRe = space.originX + 100 * scale * space.scaleInv;
      const startLeftIm = space.originY - 100 * scale * space.scaleInv;
      const startRightRe = space.originX + 200 * scale * space.scaleInv;
      const startRightIm = space.originY - 100 * scale * space.scaleInv;

      for (const message of harness.sent) {
        applyMessageToSpace(space, message);
      }

      assert.ok(Math.abs(space.scaleInv - 0.0025) < 1e-12);
      assert.ok(Math.abs(space.originX + 70 * scale * space.scaleInv - startLeftRe) < 1e-12);
      assert.ok(Math.abs(space.originY - 85 * scale * space.scaleInv - startLeftIm) < 1e-12);
      assert.ok(Math.abs(space.originX + 270 * scale * space.scaleInv - startRightRe) < 1e-12);
      assert.ok(Math.abs(space.originY - 85 * scale * space.scaleInv - startRightIm) < 1e-12);

      // Parallel two-finger drag within one frame emits only Pan (zero zoom noise).
      harness.sent.length = 0;
      harness.emit("pointermove", { pointerId: 10, clientX: 80, clientY: 95 });
      harness.emit("pointermove", { pointerId: 20, clientX: 280, clientY: 95 });
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 20, dy: 20 } }]);
    });
  });

  void it("hands off cleanly across 1->2->1 fingers, ignores a 3rd pointer, and guards zero distance", () => {
    withControllerHarness(1, harness => {
      // 1-finger drag accumulates pending pan, then a 2nd finger down flushes it before anchoring.
      harness.emit("pointerdown", { pointerId: 1, button: 0, clientX: 10, clientY: 20 });
      harness.emit("pointermove", { pointerId: 1, clientX: 25, clientY: 30 });
      assert.equal(harness.sent.length, 0);

      harness.emit("pointerdown", { pointerId: 2, button: 0, clientX: 125, clientY: 30 });
      assert.deepEqual(
        [...harness.sent],
        [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 15, dy: 10 } }],
      );

      // Accidental 3rd finger must neither be captured nor disrupt active pinch tracking.
      harness.emit("pointerdown", { pointerId: 3, button: 0, clientX: 400, clientY: 400 });
      assert.deepEqual(harness.capturedPointers, [1, 2]);
      harness.emit("pointermove", { pointerId: 3, clientX: 450, clientY: 450 });
      assert.equal(harness.pendingRafCount(), 0);

      // Move finger 2 and lift it before rAF: trailing pinch flushes in 1 atomic message, then
      // finger 1 pans smoothly from (25, 30) with zero jump.
      harness.sent.length = 0;
      harness.emit("pointermove", { pointerId: 2, clientX: 145, clientY: 30 });
      harness.emit("pointercancel", { pointerId: 2 });
      assert.equal(harness.sent.length, 1);
      const pinchCommand = harness.sent[0];
      assert.ok(pinchCommand?.type === CLIENT_TRANSFORM_VIEW);
      assert.deepEqual(pinchCommand.pan, { dx: 10, dy: 0 });
      assert.ok((pinchCommand.anchored?.logScale ?? 0) > 0);

      harness.sent.length = 0;
      harness.emit("pointermove", { pointerId: 1, clientX: 30, clientY: 38 });
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: 5, dy: 8 } }]);

      // Pinching two fingers to identical coordinates emits midpoint pan without zoom.
      harness.sent.length = 0;
      harness.emit("pointerdown", { pointerId: 4, button: 0, clientX: 50, clientY: 38 });
      harness.emit("pointermove", { pointerId: 4, clientX: 30, clientY: 38 });
      harness.flushNextRaf();
      assert.deepEqual(harness.sent, [{ type: CLIENT_TRANSFORM_VIEW, pan: { dx: -10, dy: 0 } }]);
    });
  });

  void it("preserves pinch log-factor laws, midpoint invariance, and scale ratio across arbitrary gestures", () => {
    fc.assert(
      fc.property(
        fc.record({
          scale: fc.double({ min: 0.5, max: 4, noNaN: true }),
          startMidX: fc.double({ min: 100, max: 1_000, noNaN: true }),
          startMidY: fc.double({ min: 100, max: 1_000, noNaN: true }),
          shiftX: fc.double({ min: -200, max: 200, noNaN: true }),
          shiftY: fc.double({ min: -200, max: 200, noNaN: true }),
          angle: fc.double({ min: 0, max: Math.PI * 2, noNaN: true }),
          startDist: fc.double({ min: 2, max: 500, noNaN: true }),
          endDist: fc.double({ min: 2, max: 500, noNaN: true }),
          thirdDist: fc.double({ min: 2, max: 500, noNaN: true }),
        }),
        assertPinchGestureInvariants,
      ),
      { numRuns: 100 },
    );
  });
});

function assertPinchGestureInvariants(sample: PinchCase): void {
  const f12 = computePinchZoomFactor(sample.startDist, sample.endDist);
  const f21 = computePinchZoomFactor(sample.endDist, sample.startDist);
  const f23 = computePinchZoomFactor(sample.endDist, sample.thirdDist);
  const f13 = computePinchZoomFactor(sample.startDist, sample.thirdDist);
  assert.ok(Math.abs(f12 + f21) < 1e-12);
  assert.ok(Math.abs(f12 + f23 - f13) < 1e-12);

  const cosA = Math.cos(sample.angle);
  const sinA = Math.sin(sample.angle);
  const halfStartX = 0.5 * sample.startDist * cosA;
  const halfStartY = 0.5 * sample.startDist * sinA;
  const endMidX = sample.startMidX + sample.shiftX;
  const endMidY = sample.startMidY + sample.shiftY;
  const halfEndX = 0.5 * sample.endDist * cosA;
  const halfEndY = 0.5 * sample.endDist * sinA;

  withControllerHarness(sample.scale, harness => {
    harness.emit("pointerdown", {
      pointerId: 1,
      button: 0,
      clientX: sample.startMidX - halfStartX,
      clientY: sample.startMidY - halfStartY,
    });
    harness.emit("pointerdown", {
      pointerId: 2,
      button: 0,
      clientX: sample.startMidX + halfStartX,
      clientY: sample.startMidY + halfStartY,
    });
    harness.emit("pointermove", {
      pointerId: 1,
      clientX: endMidX - halfEndX,
      clientY: endMidY - halfEndY,
    });
    harness.emit("pointermove", {
      pointerId: 2,
      clientX: endMidX + halfEndX,
      clientY: endMidY + halfEndY,
    });
    harness.flushNextRaf();
    assert.ok(harness.sent.length <= 2);

    const space: SimulatedSpace = { originX: -2, originY: 2, scaleInv: 0.005 };
    const beforeMidRe = space.originX + sample.startMidX * sample.scale * space.scaleInv;
    const beforeMidIm = space.originY - sample.startMidY * sample.scale * space.scaleInv;
    for (const message of harness.sent) {
      applyMessageToSpace(space, message);
    }

    const clampedLogRatio = Math.max(
      -10,
      Math.min(10, Math.log(sample.endDist / sample.startDist)),
    );
    const expectedScale = 0.005 * Math.exp(-clampedLogRatio);
    assert.ok(Math.abs(space.scaleInv - expectedScale) <= 1e-11 * expectedScale);
    assert.ok(
      Math.abs(space.originX + endMidX * sample.scale * space.scaleInv - beforeMidRe) < 1e-11,
    );
    assert.ok(
      Math.abs(space.originY - endMidY * sample.scale * space.scaleInv - beforeMidIm) < 1e-11,
    );
  });
}

function withControllerHarness(scale: number, run: (harness: ControllerHarness) => void): void {
  const listeners = new Map<string, EventListenerFn>();
  const capturedPointers: number[] = [];
  const fakeStage = {
    setPointerCapture: (pointerId: number): void => {
      capturedPointers.push(pointerId);
    },
    addEventListener: (
      type: string,
      listener: EventListenerFn,
      options?: AddEventListenerOptions,
    ): void => {
      listeners.set(type, listener);
      options?.signal?.addEventListener("abort", () => {
        listeners.delete(type);
      });
    },
  } as unknown as HTMLElement;

  const sent: ClientMessage[] = [];
  const transport: RenderTransport = {
    sendClientMessage: payload => {
      sent.push(payload);
    },
    sendOverlayResize: () => {},
    sendIndicatorSettings: () => {},
  };

  const rafCallbacks = new Map<number, FrameRequestCallback>();
  let nextRafId = 1;
  const originalRaf = globalThis.requestAnimationFrame;
  const originalCancelRaf = globalThis.cancelAnimationFrame;
  const originalInnerHeight = globalThis.innerHeight;
  Object.defineProperty(globalThis, "requestAnimationFrame", {
    value: (callback: FrameRequestCallback): number => {
      const id = nextRafId;
      nextRafId += 1;
      rafCallbacks.set(id, callback);
      return id;
    },
    configurable: true,
  });
  Object.defineProperty(globalThis, "cancelAnimationFrame", {
    value: (id: number): void => {
      rafCallbacks.delete(id);
    },
    configurable: true,
  });
  Object.defineProperty(globalThis, "innerHeight", { value: 800, configurable: true });

  const dispose = initializePointerController(transport, fakeStage, {
    getScale: () => scale,
  } as unknown as Viewport);

  try {
    run({
      listeners,
      capturedPointers,
      sent,
      emit: (type, event) => {
        const listener = listeners.get(type);
        assert.ok(listener, `Expected listener registered for '${type}'`);
        listener(event);
      },
      pendingRafCount: () => rafCallbacks.size,
      flushNextRaf: () => {
        const [firstEntry] = rafCallbacks.entries();
        assert.ok(firstEntry);
        rafCallbacks.delete(firstEntry[0]);
        firstEntry[1](16);
      },
      dispose,
    });
  } finally {
    dispose();
    Object.defineProperty(globalThis, "requestAnimationFrame", {
      value: originalRaf,
      configurable: true,
    });
    Object.defineProperty(globalThis, "cancelAnimationFrame", {
      value: originalCancelRaf,
      configurable: true,
    });
    Object.defineProperty(globalThis, "innerHeight", {
      value: originalInnerHeight,
      configurable: true,
    });
  }
}

function applyMessageToSpace(space: SimulatedSpace, message: ClientMessage): void {
  if (message.type !== CLIENT_TRANSFORM_VIEW) {
    return;
  }
  if (message.pan !== undefined && (message.pan.dx !== 0 || message.pan.dy !== 0)) {
    space.originX += -message.pan.dx * space.scaleInv;
    space.originY -= -message.pan.dy * space.scaleInv;
  }
  const { anchored } = message;
  if (anchored === undefined) {
    return;
  }
  let remaining = Math.max(-10, Math.min(10, anchored.logScale ?? 0));
  for (let step = 0; step < 20 && remaining !== 0; step += 1) {
    const clampedStep = Math.max(-0.5, Math.min(0.5, remaining));
    const nextScale = space.scaleInv * Math.exp(-clampedStep);
    const scaleDelta = space.scaleInv - nextScale;
    space.originX += anchored.anchorX * scaleDelta;
    space.originY -= anchored.anchorY * scaleDelta;
    space.scaleInv = nextScale;
    remaining -= clampedStep;
  }
}
