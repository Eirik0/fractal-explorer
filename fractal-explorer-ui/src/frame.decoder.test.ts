import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { decodeFrame } from "./frame.decoder.ts";

void describe("decodeFrame", () => {
  void it("decodes header, cursors, splits, and RGBA pixels", () => {
    const pixelA = 0xff1e_140a;
    const pixelB = 0xff3c_3228;
    const raw = new Uint32Array([7, 2, 1, 1, 1, 1, 0, 1, 0, 1, 1, pixelA, pixelB]);

    const decoded = decodeFrame(raw.buffer);
    assert.ok(decoded);

    assert.equal(decoded.renderId_, 7);
    assert.equal(decoded.width_, 2);
    assert.equal(decoded.height_, 1);
    assert.deepEqual([...decoded.cursors_], [1, 0]);
    assert.deepEqual([...decoded.splits_], [1, 0, 1, 1]);
    assert.deepEqual([...decoded.pixels_], [pixelA, pixelB]);
    assert.notEqual(decoded.cursors_.buffer, raw.buffer);
    assert.notEqual(decoded.splits_.buffer, raw.buffer);
    assert.equal(decoded.pixels_.buffer, raw.buffer);
  });

  void it("decodes idle frames with zero cursors and zero splits", () => {
    const raw = new Uint32Array([12, 1, 1, 0, 0, 0xff00_0000]);
    const decoded = decodeFrame(raw.buffer);
    assert.ok(decoded);

    assert.equal(decoded.renderId_, 12);
    assert.equal(decoded.cursors_.length, 0);
    assert.equal(decoded.splits_.length, 0);
    assert.deepEqual([...decoded.pixels_], [0xff00_0000]);
  });

  void it("rejects unaligned, truncated, zero-sized, or mismatched buffers", () => {
    assert.equal(decodeFrame(new ArrayBuffer(22)), undefined);
    assert.equal(decodeFrame(new Uint32Array([1, 2, 2]).buffer), undefined);
    assert.equal(decodeFrame(new Uint32Array([1, 0, 1, 0, 0]).buffer), undefined);
    assert.equal(decodeFrame(new Uint32Array([1, 2, 0, 0, 0]).buffer), undefined);
    assert.equal(decodeFrame(new Uint32Array([1, 2, 2, 1, 0, 5, 5, 0, 0, 0]).buffer), undefined);
  });
});
