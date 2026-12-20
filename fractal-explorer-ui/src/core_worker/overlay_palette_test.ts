import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  OVERLAY_COLOR_MONOCHROME,
  OVERLAY_COLOR_PASS,
  OVERLAY_COLOR_THREAD,
} from "../core_protocol/transport_api.ts";
import {
  MONOCHROME_OVERLAY_STYLE,
  formatWorkerBadge,
  resolveOverlayStyle,
  unpackPassIndex,
  unpackWorkerId,
} from "./overlay_palette.ts";

void describe("overlay_palette", () => {
  void it("unpacks worker IDs and pass indices and formats corner badges", () => {
    const packed = (7 << 16) | 13;
    assert.equal(unpackWorkerId(packed), 13);
    assert.equal(unpackPassIndex(packed), 7);
    assert.equal(formatWorkerBadge(0, 5), "T0 · 1x");
    assert.equal(formatWorkerBadge(13, 7), "T13 · 16x");
    assert.equal(formatWorkerBadge(2, 0), "T2 · 1/4096");
    assert.equal(formatWorkerBadge(4, 11), "T4 · 4096x");
  });

  void it("resolves monochrome, distinct golden-angle thread colors, and all 12 pass colors", () => {
    const packed0 = (0 << 16) | 0;
    const packed1 = (5 << 16) | 1;
    const packedHighWorker = (11 << 16) | 96;

    assert.equal(resolveOverlayStyle(packed0, OVERLAY_COLOR_MONOCHROME), MONOCHROME_OVERLAY_STYLE);
    assert.equal(resolveOverlayStyle(packed1, OVERLAY_COLOR_MONOCHROME), MONOCHROME_OVERLAY_STYLE);

    const thread0 = resolveOverlayStyle(packed0, OVERLAY_COLOR_THREAD);
    const thread1 = resolveOverlayStyle(packed1, OVERLAY_COLOR_THREAD);
    const thread96 = resolveOverlayStyle(packedHighWorker, OVERLAY_COLOR_THREAD);
    assert.ok(thread0.startsWith("hsl("));
    assert.notEqual(thread0, thread1);
    assert.ok(thread96.startsWith("hsl("));

    const passStyles = new Set<string>();
    for (let pass = 0; pass < 12; pass += 1) {
      const style = resolveOverlayStyle((pass << 16) | 2, OVERLAY_COLOR_PASS);
      assert.ok(style.startsWith("hsl("));
      passStyles.add(style);
      assert.match(formatWorkerBadge(2, pass), /^T2 · (1\/\d+|\d+x)$/u);
    }
    assert.equal(passStyles.size, 12);
  });
});
