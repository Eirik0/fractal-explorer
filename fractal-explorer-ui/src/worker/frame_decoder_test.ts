import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { EMPTY_WORDS, decodeFrame } from "./frame_decoder.ts";

void describe("decodeFrame", () => {
  void it("decodes header, cursors, splits, completed regions, and RGBA pixels", () => {
    const pixelA = 0xff1e_140a;
    const pixelB = 0xff3c_3228;
    const raw = new Uint32Array([7, 2, 1, 1, 1, 1, 1, 0, 1, 0, 1, 1, 0, 0, 1, 1, pixelA, pixelB]);

    const decoded = decodeFrame(raw.buffer);

    assert.equal(decoded.renderId, 7);
    assert.equal(decoded.width, 2);
    assert.equal(decoded.height, 1);
    assert.deepEqual([...decoded.cursors], [1, 0]);
    assert.deepEqual([...decoded.splits], [1, 0, 1, 1]);
    assert.deepEqual([...decoded.completed], [0, 0, 1, 1]);
    assert.deepEqual([...decoded.pixels], [pixelA, pixelB]);
    assert.notEqual(decoded.cursors.buffer, raw.buffer);
    assert.notEqual(decoded.splits.buffer, raw.buffer);
    assert.notEqual(decoded.completed.buffer, raw.buffer);
    assert.equal(decoded.pixels.buffer, raw.buffer);
  });

  void it("reuses EMPTY_WORDS for idle frames with zero cursors, splits, and completed regions", () => {
    const raw = new Uint32Array([12, 1, 1, 0, 0, 0, 0xff00_0000]);
    const decoded = decodeFrame(raw.buffer);

    assert.equal(decoded.renderId, 12);
    assert.equal(decoded.cursors, EMPTY_WORDS);
    assert.equal(decoded.splits, EMPTY_WORDS);
    assert.equal(decoded.completed, EMPTY_WORDS);
    assert.deepEqual([...decoded.pixels], [0xff00_0000]);
  });

  void it("asserts wire-protocol frame layout invariants", () => {
    assert.throws(() => decodeFrame(new ArrayBuffer(22)));
    assert.throws(() => decodeFrame(new Uint32Array([1, 2, 2, 0, 0]).buffer));
    assert.throws(() => decodeFrame(new Uint32Array([1, 2, 2, 1, 0, 0, 5, 5, 0, 0, 0]).buffer));
  });
});
