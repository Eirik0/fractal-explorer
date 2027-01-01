import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  DEFAULT_INDICATOR_SETTINGS,
  assertValidFadeDurationMs,
  hasReachedSeq,
  nextClientSeq,
} from "./render_transport.ts";
import {
  DEFAULT_OVERLAY_FADE_MS,
  MAX_OVERLAY_FADE_MS,
  MIN_OVERLAY_FADE_MS,
  OVERLAY_COLOR_THREAD,
} from "./transport_api.ts";

void describe("RenderTransport helpers and overlay defaults", () => {
  void it("advances u32 sequence numbers monotonically and skips zero on wraparound", () => {
    assert.equal(nextClientSeq(0), 1);
    assert.equal(nextClientSeq(1), 2);
    assert.equal(nextClientSeq(0xffff_fffe), 0xffff_ffff);
    assert.equal(nextClientSeq(0xffff_ffff), 1);

    assert.equal(hasReachedSeq(0, 1), false);
    assert.equal(hasReachedSeq(1, 1), true);
    assert.equal(hasReachedSeq(1, 2), false);
    assert.equal(hasReachedSeq(2, 1), true);
    assert.equal(hasReachedSeq(1, 0xffff_ffff), true);
    assert.equal(hasReachedSeq(0xffff_ffff, 1), false);
    assert.throws(() => {
      hasReachedSeq(1, 0);
    });
  });

  void it("exports off-by-default By Thread indicator defaults and validates fadeDurationMs bounds", () => {
    assert.deepEqual(DEFAULT_INDICATOR_SETTINGS, {
      highContrast: false,
      renderIndicator: false,
      cursorTrails: false,
      activeRegions: false,
      splitIndicator: false,
      completionIndicator: false,
      colorMode: OVERLAY_COLOR_THREAD,
      fadeDurationMs: DEFAULT_OVERLAY_FADE_MS,
    });
    assert.equal(MAX_OVERLAY_FADE_MS, 4000);

    assert.doesNotThrow(() => {
      assertValidFadeDurationMs(MIN_OVERLAY_FADE_MS);
    });
    assert.doesNotThrow(() => {
      assertValidFadeDurationMs(DEFAULT_OVERLAY_FADE_MS);
    });
    assert.doesNotThrow(() => {
      assertValidFadeDurationMs(MAX_OVERLAY_FADE_MS);
    });
    assert.throws(() => {
      assertValidFadeDurationMs(MIN_OVERLAY_FADE_MS - 1);
    });
    assert.throws(() => {
      assertValidFadeDurationMs(MAX_OVERLAY_FADE_MS + 1);
    });
    assert.throws(() => {
      assertValidFadeDurationMs(Number.NaN);
    });
    assert.throws(() => {
      assertValidFadeDurationMs(Number.POSITIVE_INFINITY);
    });
  });
});
