import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import { FRAME_HEADER_WORDS } from "./frame_api.ts";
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

  void it("round-trips arbitrary valid binary frames", () => {
    const u32Arb = fc.integer({ min: 0, max: 0xffff_ffff });
    const frameArb = fc.record({
      renderId: u32Arb,
      width: fc.integer({ min: 1, max: 16 }),
      height: fc.integer({ min: 1, max: 16 }),
      cursors: fc.array(fc.tuple(u32Arb, u32Arb), { maxLength: 4 }),
      splits: fc.array(fc.tuple(u32Arb, u32Arb, u32Arb, u32Arb), { maxLength: 4 }),
      completed: fc.array(fc.tuple(u32Arb, u32Arb, u32Arb, u32Arb), { maxLength: 4 }),
    });

    fc.assert(
      fc.property(frameArb, ({ renderId, width, height, cursors, splits, completed }) => {
        const flatCursors = cursors.flat();
        const flatSplits = splits.flat();
        const flatCompleted = completed.flat();
        const pixelCount = width * height;
        const raw = new Uint32Array(
          FRAME_HEADER_WORDS
            + flatCursors.length
            + flatSplits.length
            + flatCompleted.length
            + pixelCount,
        );
        raw.set([renderId, width, height, cursors.length, splits.length, completed.length], 0);
        let offset = FRAME_HEADER_WORDS;
        raw.set(flatCursors, offset);
        offset += flatCursors.length;
        raw.set(flatSplits, offset);
        offset += flatSplits.length;
        raw.set(flatCompleted, offset);
        offset += flatCompleted.length;
        for (let i = 0; i < pixelCount; i += 1) {
          raw[offset + i] = (0xff00_0000 | i) >>> 0;
        }

        const decoded = decodeFrame(raw.buffer);
        assert.equal(decoded.renderId, renderId);
        assert.equal(decoded.width, width);
        assert.equal(decoded.height, height);
        assert.deepEqual([...decoded.cursors], flatCursors);
        assert.deepEqual([...decoded.splits], flatSplits);
        assert.deepEqual([...decoded.completed], flatCompleted);
        assert.equal(decoded.pixels.length, pixelCount);
        assert.equal(decoded.cursors === EMPTY_WORDS, cursors.length === 0);
        assert.equal(decoded.splits === EMPTY_WORDS, splits.length === 0);
        assert.equal(decoded.completed === EMPTY_WORDS, completed.length === 0);
      }),
      { numRuns: 100 },
    );
  });
});
