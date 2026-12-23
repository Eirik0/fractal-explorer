import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import {
  type ClientMessage,
  MAX_IMAGE_DIMENSION,
  MAX_IMAGE_PIXELS,
} from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { type OverlayResize } from "../core_protocol/transport_api.ts";
import { Viewport, computeViewportSizes } from "./viewport.ts";

void describe("computeViewportSizes", () => {
  void it("scales both fractal and overlay canvases by pixelRatio when HiDPI is enabled", () => {
    assert.deepEqual(computeViewportSizes(1000, 500, 2, true), {
      width: 2000,
      height: 1000,
      overlayWidth: 2000,
      overlayHeight: 1000,
      effectiveScale: 2,
    });
  });

  void it("keeps overlay at native pixelRatio when fractal HiDPI rendering is disabled", () => {
    assert.deepEqual(computeViewportSizes(1000, 500, 2, false), {
      width: 1000,
      height: 500,
      overlayWidth: 2000,
      overlayHeight: 1000,
      effectiveScale: 1,
    });
  });

  void it("suppresses zero-pixel minimized window dimensions", () => {
    assert.equal(computeViewportSizes(0, 500, 2, true), undefined);
    assert.equal(computeViewportSizes(800, 0, 1, false), undefined);
  });

  void it("clamps oversized viewports proportionally to server dimension and 32 Mpx area limits", () => {
    const areaClamped = computeViewportSizes(11_520, 6_480, 1, false);
    assert.ok(areaClamped);
    assert.ok(areaClamped.width <= 16_384 && areaClamped.height <= 16_384);
    assert.ok(areaClamped.width * areaClamped.height <= 33_554_432);
    assert.equal(areaClamped.effectiveScale, areaClamped.width / 11_520);

    const dimClamped = computeViewportSizes(20_000, 100, 1, false);
    assert.ok(dimClamped);
    assert.equal(dimClamped.width, 16_384);
    assert.ok(dimClamped.height >= 1 && dimClamped.width * dimClamped.height <= 33_554_432);
    assert.equal(dimClamped.effectiveScale, dimClamped.width / 20_000);
  });

  void it("respects governed Wasm maxPixels caps (256 MiB and 512 MiB tiers)", () => {
    const capped256 = computeViewportSizes(3_840, 2_160, 2, true, 8_388_608);
    assert.ok(capped256);
    assert.ok(capped256.width * capped256.height <= 8_388_608);
    assert.equal(capped256.overlayWidth, 7_680);
    assert.equal(capped256.overlayHeight, 4_320);
    assert.equal(capped256.effectiveScale, capped256.width / 3_840);

    const capped512 = computeViewportSizes(3_840, 2_160, 2, true, 16_777_216);
    assert.ok(capped512);
    assert.ok(capped512.width * capped512.height <= 16_777_216);
    assert.ok(capped512.width > capped256.width);
  });

  void it("aborts resize and matchMedia listeners deterministically on Viewport.dispose()", () => {
    const target = globalThis as Record<string, unknown>;
    const saved = new Map<string, PropertyDescriptor | undefined>();
    const activeListeners = new Set<() => void>();
    const posted: (ClientMessage | OverlayResize)[] = [];

    const overrides: readonly (readonly [string, unknown])[] = [
      ["devicePixelRatio", 2],
      ["innerWidth", 800],
      ["innerHeight", 600],
      [
        "addEventListener",
        (_type: string, listener: () => void, options?: AddEventListenerOptions): void => {
          activeListeners.add(listener);
          options?.signal?.addEventListener("abort", () => {
            activeListeners.delete(listener);
          });
        },
      ],
      [
        "matchMedia",
        (): {
          readonly addEventListener: (
            type: string,
            listener: () => void,
            options?: AddEventListenerOptions,
          ) => void;
        } => ({
          addEventListener: (
            _type: string,
            listener: () => void,
            options?: AddEventListenerOptions,
          ): void => {
            activeListeners.add(listener);
            options?.signal?.addEventListener("abort", () => {
              activeListeners.delete(listener);
            });
          },
        }),
      ],
    ];

    for (const [key, value] of overrides) {
      saved.set(key, Object.getOwnPropertyDescriptor(target, key));
      Object.defineProperty(target, key, { value, configurable: true, writable: true });
    }

    try {
      const fakeTransport: RenderTransport = {
        sendClientMessage: message => {
          posted.push(message);
        },
        sendOverlayResize: resize => {
          posted.push(resize);
        },
        sendIndicatorSettings: () => {},
      };

      const viewport = new Viewport(fakeTransport);
      assert.equal(posted.length, 2);
      assert.equal(activeListeners.size, 2);

      viewport.dispose();
      assert.equal(activeListeners.size, 0);
    } finally {
      for (const [key, descriptor] of saved) {
        if (descriptor) {
          Object.defineProperty(target, key, descriptor);
        } else {
          Reflect.deleteProperty(target, key);
        }
      }
    }
  });

  void it("preserves server dimension/area bounds and positive scales across arbitrary viewports", () => {
    fc.assert(
      fc.property(
        fc.record({
          cssWidth: fc.integer({ min: 1, max: 40_000 }),
          cssHeight: fc.integer({ min: 1, max: 40_000 }),
          pixelRatio: fc.double({ min: 0.5, max: 4, noNaN: true }),
          useHighDpi: fc.boolean(),
        }),
        ({ cssWidth, cssHeight, pixelRatio, useHighDpi }) => {
          const sizes = computeViewportSizes(cssWidth, cssHeight, pixelRatio, useHighDpi);
          assert.ok(sizes);
          assert.ok(Number.isInteger(sizes.width) && sizes.width >= 1);
          assert.ok(Number.isInteger(sizes.height) && sizes.height >= 1);
          assert.ok(sizes.width <= MAX_IMAGE_DIMENSION);
          assert.ok(sizes.height <= MAX_IMAGE_DIMENSION);
          assert.ok(sizes.width * sizes.height <= MAX_IMAGE_PIXELS);
          assert.ok(Number.isFinite(sizes.effectiveScale) && sizes.effectiveScale > 0);
          assert.ok(sizes.overlayWidth >= 1 && sizes.overlayHeight >= 1);
        },
      ),
      { numRuns: 100 },
    );
  });
});
