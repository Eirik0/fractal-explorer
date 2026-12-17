import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { initializeMouseController, normalizeWheelDelta } from "./mouse_controller.ts";
import { type Viewport } from "./viewport.ts";

void describe("normalizeWheelDelta", () => {
  void it("preserves pixel wheel deltas and scales line and page modes", () => {
    assert.equal(normalizeWheelDelta(-120, 0, 900), -120);
    assert.equal(normalizeWheelDelta(3, 1, 900), 96);
    assert.equal(normalizeWheelDelta(-0.5, 2, 800), -400);
  });

  void it("registers pointer and wheel listeners with an AbortSignal and tears them down on dispose", () => {
    const activeEvents = new Set<string>();
    const fakeCanvas = {
      addEventListener: (
        type: string,
        _listener: unknown,
        options?: AddEventListenerOptions,
      ): void => {
        activeEvents.add(type);
        options?.signal?.addEventListener("abort", () => {
          activeEvents.delete(type);
        });
      },
    } as unknown as HTMLCanvasElement;

    const noopTransport: RenderTransport = {
      sendClientMessage: () => {},
      sendOverlayResize: () => {},
      sendIndicatorSettings: () => {},
    };
    const dispose = initializeMouseController(noopTransport, fakeCanvas, {
      getScale: () => 1,
    } as unknown as Viewport);
    assert.equal(activeEvents.size, 6);
    dispose();
    assert.equal(activeEvents.size, 0);
  });
});
