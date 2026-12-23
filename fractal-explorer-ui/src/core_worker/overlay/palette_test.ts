import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { PASS_LABELS } from "../../core_protocol/pass_labels.ts";
import { PASS_COUNT } from "../../core_protocol/protocol_api.ts";
import {
  OVERLAY_COLOR_MONOCHROME,
  OVERLAY_COLOR_PASS,
  OVERLAY_COLOR_THREAD,
} from "../../core_protocol/transport_api.ts";
import { formatWorkerBadge, resolveOverlayStyle } from "./palette.ts";

void describe("overlay/palette", () => {
  void it("formats corner badges from the shared PASS_LABELS schedule", () => {
    assert.equal(PASS_LABELS.length, PASS_COUNT);
    assert.equal(formatWorkerBadge(0, 5), "T0 · 1x");
    assert.equal(formatWorkerBadge(13, 7), "T13 · 16x");
    assert.equal(formatWorkerBadge(2, 0), "T2 · 1/4096");
    assert.equal(formatWorkerBadge(4, 11), "T4 · 4096x");
  });

  void it("resolves monochrome, distinct golden-angle thread colors, and all 12 pass colors", () => {
    const packed0 = (0 << 16) | 0;
    const packed1 = (5 << 16) | 1;
    const packedHighWorker = (11 << 16) | 96;

    assert.equal(resolveOverlayStyle(packed0, OVERLAY_COLOR_MONOCHROME), "rgb(255 255 255)");
    assert.equal(resolveOverlayStyle(packed1, OVERLAY_COLOR_MONOCHROME), "rgb(255 255 255)");

    const thread0 = resolveOverlayStyle(packed0, OVERLAY_COLOR_THREAD);
    const thread1 = resolveOverlayStyle(packed1, OVERLAY_COLOR_THREAD);
    const thread96 = resolveOverlayStyle(packedHighWorker, OVERLAY_COLOR_THREAD);
    assert.ok(thread0.startsWith("hsl("));
    assert.notEqual(thread0, thread1);
    assert.ok(thread96.startsWith("hsl("));

    const passStyles = new Set<string>();
    for (let pass = 0; pass < PASS_LABELS.length; pass += 1) {
      const style = resolveOverlayStyle((pass << 16) | 2, OVERLAY_COLOR_PASS);
      assert.ok(style.startsWith("hsl("));
      passStyles.add(style);
      assert.match(formatWorkerBadge(2, pass), /^T2 · (1\/\d+|\d+x)$/u);
    }
    assert.equal(passStyles.size, PASS_LABELS.length);
  });
});
