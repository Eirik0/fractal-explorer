import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { CLIENT_PAN, CLIENT_ZOOM, type ClientMessage } from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { initializeMouseController, normalizeWheelDelta } from "./mouse_controller.ts";
import { type Viewport } from "./viewport.ts";

type EventListenerFn = (event: unknown) => void;

void describe("mouse_controller", () => {
  void it("preserves pixel wheel deltas and scales line and page modes", () => {
    assert.equal(normalizeWheelDelta(-120, 0, 900), -120);
    assert.equal(normalizeWheelDelta(3, 1, 900), 96);
    assert.equal(normalizeWheelDelta(-0.5, 2, 800), -400);
  });

  void it("coalesces pointermove Pan deltas per rAF and flushes before wheel, pointerup, or dispose", () => {
    const listeners = new Map<string, EventListenerFn>();
    const fakeCanvas = {
      setPointerCapture: () => {},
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
    } as unknown as HTMLCanvasElement;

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
    const origRaf = globalThis.requestAnimationFrame;
    const origCancelRaf = globalThis.cancelAnimationFrame;
    const origInnerHeight = globalThis.innerHeight;
    Object.defineProperty(globalThis, "requestAnimationFrame", {
      value: (cb: FrameRequestCallback): number => {
        const id = nextRafId;
        nextRafId += 1;
        rafCallbacks.set(id, cb);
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

    try {
      const dispose = initializeMouseController(transport, fakeCanvas, {
        getScale: () => 2,
      } as unknown as Viewport);
      assert.equal(listeners.size, 6);

      listeners.get("pointerdown")?.({ pointerId: 1, button: 0, clientX: 10, clientY: 20 });
      listeners.get("pointermove")?.({ pointerId: 1, clientX: 13, clientY: 25 });
      listeners.get("pointermove")?.({ pointerId: 1, clientX: 18, clientY: 23 });
      assert.equal(sent.length, 0);
      assert.equal(rafCallbacks.size, 1);

      // One rAF tick flushes the summed Pan delta ((3+5)*2 = 16, (5-2)*2 = 6).
      const [firstEntry] = rafCallbacks.entries();
      assert.ok(firstEntry);
      rafCallbacks.delete(firstEntry[0]);
      firstEntry[1](16);
      assert.deepEqual(sent, [{ type: CLIENT_PAN, dx: 16, dy: 6 }]);

      // Wheel flushes any pending Pan delta immediately before sending Zoom.
      listeners.get("pointermove")?.({ pointerId: 1, clientX: 20, clientY: 23 });
      assert.equal(rafCallbacks.size, 1);
      listeners.get("wheel")?.({
        preventDefault: () => {},
        deltaY: -100,
        deltaMode: 0,
        clientX: 50,
        clientY: 60,
      });
      assert.equal(rafCallbacks.size, 0);
      assert.deepEqual(sent, [
        { type: CLIENT_PAN, dx: 16, dy: 6 },
        { type: CLIENT_PAN, dx: 4, dy: 0 },
        { type: CLIENT_ZOOM, x: 100, y: 120, delta: -100 },
      ]);

      // Pointerup flushes trailing Pan immediately.
      listeners.get("pointermove")?.({ pointerId: 1, clientX: 21, clientY: 24 });
      listeners.get("pointerup")?.({ pointerId: 1 });
      assert.deepEqual(sent.at(-1), { type: CLIENT_PAN, dx: 2, dy: 2 });

      // Dispose cancels any pending rAF and removes all listeners.
      listeners.get("pointerdown")?.({ pointerId: 2, button: 0, clientX: 0, clientY: 0 });
      listeners.get("pointermove")?.({ pointerId: 2, clientX: 5, clientY: 5 });
      assert.equal(rafCallbacks.size, 1);
      dispose();
      assert.equal(rafCallbacks.size, 0);
      assert.equal(listeners.size, 0);
    } finally {
      Object.defineProperty(globalThis, "requestAnimationFrame", {
        value: origRaf,
        configurable: true,
      });
      Object.defineProperty(globalThis, "cancelAnimationFrame", {
        value: origCancelRaf,
        configurable: true,
      });
      Object.defineProperty(globalThis, "innerHeight", {
        value: origInnerHeight,
        configurable: true,
      });
    }
  });
});
