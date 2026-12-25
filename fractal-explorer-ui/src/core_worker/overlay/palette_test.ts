import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { PASS_COUNT } from "../../core_protocol/protocol_api.ts";
import {
  OVERLAY_COLOR_MONOCHROME,
  OVERLAY_COLOR_PASS,
  OVERLAY_COLOR_THREAD,
} from "../../core_protocol/transport_api.ts";
import { resolveOverlayStyle } from "./palette.ts";

void describe("overlay/palette", () => {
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
    for (let pass = 0; pass < PASS_COUNT; pass += 1) {
      const style = resolveOverlayStyle((pass << 16) | 2, OVERLAY_COLOR_PASS);
      assert.ok(style.startsWith("hsl("));
      passStyles.add(style);
    }
    assert.equal(passStyles.size, PASS_COUNT);
  });
});
