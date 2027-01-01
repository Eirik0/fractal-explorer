import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import { PASS_COUNT } from "../core_protocol/protocol_api.ts";
import {
  ACTIVE_WORKER_WORDS,
  FRAME_HEADER_WORDS,
  FRAME_PAN_X_WORD,
  FRAME_PAN_Y_WORD,
  FRAME_PASS_PROGRESS_OFFSET_WORDS,
  FRAME_POSE_OFFSET_WORDS,
  FRAME_SURFACE_EPOCH_WORD,
  OVERLAY_RECT_WORDS,
  PASS_PROGRESS_WORDS,
  TILE_HEADER_WORDS,
  TILE_STEP_SHIFT,
} from "./frame_api.ts";
import {
  ACTIVE_WORKER_OFFSET,
  EMPTY_WORDS,
  OVERLAY_RECT_OFFSET,
  decodeFrame,
  decodeFrameHeader,
  encodeFrameAck,
  isFrameSettled,
  readTelemetryWord,
  unpackPassIndex,
  unpackTileStep,
  unpackTileWidth,
  unpackWorkerId,
} from "./frame_decoder.ts";

interface GoldenTile {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly step?: number;
  readonly pixels: readonly number[];
}

interface GoldenBinaryFrame {
  readonly name: string;
  readonly frameSeq: number;
  readonly renderId: number;
  readonly acknowledgedSeq: number;
  readonly passIndex: number;
  readonly completedPasses: number;
  readonly enabledPasses: number;
  readonly passProgress: readonly number[];
  readonly width: number;
  readonly height: number;
  readonly viewportPose: {
    readonly centerX: number;
    readonly centerY: number;
    readonly scaleInv: number;
    readonly rotation: number;
  };
  readonly surfaceEpoch: number;
  readonly panX: number;
  readonly panY: number;
  readonly workers: readonly number[];
  readonly splits: readonly number[];
  readonly completed: readonly number[];
  readonly tiles: readonly GoldenTile[];
  readonly words: readonly number[];
  readonly frameAckWords: readonly number[];
}

const GOLDEN_BINARY_FRAMES_URL = new URL(
  "../../../crates/fractal_state/src/binary-frames.golden.json",
  import.meta.url,
);

function writeTestPassProgress(
  words: Uint32Array,
  completedPasses: number,
  explicitProgress: readonly number[] | undefined,
): void {
  const progress =
    explicitProgress
    ?? Array.from({ length: PASS_COUNT }, (_, index) =>
      (completedPasses & (1 << index)) !== 0 ? 255 : 0,
    );
  for (let wordIndex = 0; wordIndex < PASS_PROGRESS_WORDS; wordIndex += 1) {
    const base = wordIndex * 4;
    const b0 = progress[base] ?? 0;
    const b1 = progress[base + 1] ?? 0;
    const b2 = progress[base + 2] ?? 0;
    const b3 = progress[base + 3] ?? 0;
    words[FRAME_PASS_PROGRESS_OFFSET_WORDS + wordIndex] =
      (b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)) >>> 0;
  }
}

const TILE_STEP_CODES: ReadonlyMap<number, number> = new Map([
  [1, 0],
  [2, 1],
  [4, 2],
  [8, 3],
  [16, 4],
  [32, 5],
  [64, 6],
]);

function packTestTileWidth(width: number, step: number): number {
  const code = TILE_STEP_CODES.get(step);
  assert.notEqual(code, undefined);
  return (width | ((code ?? 0) << TILE_STEP_SHIFT)) >>> 0;
}

function writeTestTiles(
  words: Uint32Array,
  startOffset: number,
  tiles: readonly GoldenTile[],
): void {
  let offset = startOffset;
  for (const tile of tiles) {
    words.set([tile.x, tile.y, packTestTileWidth(tile.width, tile.step ?? 1), tile.height], offset);
    offset += TILE_HEADER_WORDS;
    words.set(tile.pixels, offset);
    offset += tile.pixels.length;
  }
}

const DEFAULT_TEST_FRAME_OPTIONS = {
  completedPasses: 0,
  enabledPasses: 0x3ff,
  rotation: 0,
  surfaceEpoch: 1,
  panX: 0,
  panY: 0,
  workers: [] as readonly number[],
  splits: [] as readonly number[],
  completed: [] as readonly number[],
  tiles: [] as readonly GoldenTile[],
} as const;

function buildTestFrameBuffer(options: {
  readonly frameSeq: number;
  readonly renderId: number;
  readonly acknowledgedSeq: number;
  readonly passIndex: number;
  readonly completedPasses?: number;
  readonly enabledPasses?: number;
  readonly passProgress?: readonly number[];
  readonly width: number;
  readonly height: number;
  readonly centerX: number;
  readonly centerY: number;
  readonly scaleInv: number;
  readonly rotation?: number;
  readonly surfaceEpoch?: number;
  readonly panX?: number;
  readonly panY?: number;
  readonly workers?: readonly number[];
  readonly splits?: readonly number[];
  readonly completed?: readonly number[];
  readonly tiles?: readonly GoldenTile[];
}): ArrayBuffer {
  const {
    frameSeq,
    renderId,
    acknowledgedSeq,
    passIndex,
    completedPasses,
    enabledPasses,
    passProgress,
    width,
    height,
    centerX,
    centerY,
    scaleInv,
    rotation,
    surfaceEpoch,
    panX,
    panY,
    workers,
    splits,
    completed,
    tiles,
  } = { ...DEFAULT_TEST_FRAME_OPTIONS, ...options };
  const tileWords = tiles.reduce((sum, tile) => sum + TILE_HEADER_WORDS + tile.pixels.length, 0);
  const words = new Uint32Array(
    FRAME_HEADER_WORDS + workers.length + splits.length + completed.length + tileWords,
  );
  words.set(
    [
      frameSeq,
      renderId,
      acknowledgedSeq,
      passIndex,
      completedPasses,
      enabledPasses,
      width,
      height,
      workers.length / ACTIVE_WORKER_WORDS,
      splits.length / OVERLAY_RECT_WORDS,
      completed.length / OVERLAY_RECT_WORDS,
      tiles.length,
    ],
    0,
  );

  const poseView = new DataView(words.buffer, FRAME_POSE_OFFSET_WORDS * 4, 32);
  poseView.setFloat64(0, centerX, true);
  poseView.setFloat64(8, centerY, true);
  poseView.setFloat64(16, scaleInv, true);
  poseView.setFloat64(24, rotation, true);
  writeTestPassProgress(words, completedPasses, passProgress);
  words[FRAME_SURFACE_EPOCH_WORD] = surfaceEpoch >>> 0;
  words[FRAME_PAN_X_WORD] = panX >>> 0;
  words[FRAME_PAN_Y_WORD] = panY >>> 0;

  let offset = FRAME_HEADER_WORDS;
  words.set(workers, offset);
  offset += workers.length;
  words.set(splits, offset);
  offset += splits.length;
  words.set(completed, offset);
  offset += completed.length;
  writeTestTiles(words, offset, tiles);

  return words.buffer;
}

void describe("decodeFrame and FrameAck golden contract", () => {
  void it("decodes every shared golden binary frame and matches FrameAck bit-for-bit", () => {
    const cases = JSON.parse(
      readFileSync(GOLDEN_BINARY_FRAMES_URL, "utf8"),
    ) as readonly GoldenBinaryFrame[];
    assert.ok(cases.length >= 2);

    for (const testCase of cases) {
      const raw = Uint32Array.from(testCase.words);
      const decoded = decodeFrame(raw.buffer);

      assert.equal(decoded.frameSeq, testCase.frameSeq, testCase.name);
      assert.equal(decoded.renderId, testCase.renderId, testCase.name);
      assert.equal(decoded.acknowledgedSeq, testCase.acknowledgedSeq, testCase.name);
      assert.equal(decoded.passIndex, testCase.passIndex, testCase.name);
      assert.equal(decoded.completedPasses, testCase.completedPasses, testCase.name);
      assert.equal(decoded.enabledPasses, testCase.enabledPasses, testCase.name);
      assert.deepEqual(decoded.passProgress, testCase.passProgress, testCase.name);
      assert.equal(decoded.width, testCase.width, testCase.name);
      assert.equal(decoded.height, testCase.height, testCase.name);
      assert.equal(
        Object.is(decoded.viewportPose.centerX, testCase.viewportPose.centerX),
        true,
        testCase.name,
      );
      assert.equal(
        Object.is(decoded.viewportPose.centerY, testCase.viewportPose.centerY),
        true,
        testCase.name,
      );
      assert.equal(
        Object.is(decoded.viewportPose.scaleInv, testCase.viewportPose.scaleInv),
        true,
        testCase.name,
      );
      assert.equal(
        Object.is(decoded.viewportPose.rotation, testCase.viewportPose.rotation),
        true,
        testCase.name,
      );
      assert.equal(decoded.surfaceEpoch, testCase.surfaceEpoch, testCase.name);
      assert.equal(decoded.panX, testCase.panX, testCase.name);
      assert.equal(decoded.panY, testCase.panY, testCase.name);
      assert.deepEqual([...decoded.workers], testCase.workers, testCase.name);
      assert.deepEqual([...decoded.splits], testCase.splits, testCase.name);
      assert.deepEqual([...decoded.completed], testCase.completed, testCase.name);
      assert.equal(decoded.workers === EMPTY_WORDS, testCase.workers.length === 0);
      assert.equal(decoded.splits === EMPTY_WORDS, testCase.splits.length === 0);
      assert.equal(decoded.completed === EMPTY_WORDS, testCase.completed.length === 0);

      assert.equal(decoded.tiles.length, testCase.tiles.length, testCase.name);
      for (const [index, expectedTile] of testCase.tiles.entries()) {
        const actualTile = decoded.tiles[index];
        assert.ok(actualTile);
        assert.equal(actualTile.x, expectedTile.x);
        assert.equal(actualTile.y, expectedTile.y);
        assert.equal(actualTile.width, expectedTile.width);
        assert.equal(actualTile.height, expectedTile.height);
        assert.equal(actualTile.step, expectedTile.step ?? 1);
        assert.deepEqual([...actualTile.pixels], expectedTile.pixels);
        assert.equal(actualTile.pixels.buffer, raw.buffer);
      }

      const ackBuffer = encodeFrameAck(testCase.frameSeq);
      assert.deepEqual([...new Uint32Array(ackBuffer)], testCase.frameAckWords);
      assert.equal(new DataView(ackBuffer).getUint32(0, true), testCase.frameSeq);
    }
  });

  void it("asserts binary frame and FrameAck layout invariants", () => {
    assert.throws(() => decodeFrame(new ArrayBuffer(22)));
    assert.throws(() => decodeFrame(new Uint32Array(FRAME_HEADER_WORDS - 1).buffer));
    assert.throws(() =>
      decodeFrame(
        buildTestFrameBuffer({
          frameSeq: 1,
          renderId: 1,
          acknowledgedSeq: 1,
          passIndex: 0,
          width: 4,
          height: 4,
          centerX: 0,
          centerY: 0,
          scaleInv: 0,
        }),
      ),
    );
    assert.throws(() =>
      decodeFrame(
        buildTestFrameBuffer({
          frameSeq: 1,
          renderId: 1,
          acknowledgedSeq: 1,
          passIndex: 0,
          width: 4,
          height: 4,
          centerX: -2,
          centerY: 2,
          scaleInv: 0.5,
          tiles: [{ x: 3, y: 0, width: 2, height: 1, pixels: [0xff00_0000, 0xff00_0000] }],
        }),
      ),
    );
    assert.throws(() =>
      decodeFrame(
        buildTestFrameBuffer({
          frameSeq: 1,
          renderId: 1,
          acknowledgedSeq: 1,
          passIndex: 0,
          completedPasses: 0x04,
          enabledPasses: 0x03,
          width: 4,
          height: 4,
          centerX: -2,
          centerY: 2,
          scaleInv: 0.5,
        }),
      ),
    );
    assert.throws(() =>
      decodeFrame(
        buildTestFrameBuffer({
          frameSeq: 1,
          renderId: 1,
          acknowledgedSeq: 1,
          passIndex: 6,
          completedPasses: 0,
          enabledPasses: 1 << 6,
          passProgress: [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
          width: 4,
          height: 4,
          centerX: 0,
          centerY: 0,
          scaleInv: 1,
        }),
      ),
    );
    assert.throws(() =>
      decodeFrame(
        buildTestFrameBuffer({
          frameSeq: 1,
          renderId: 1,
          acknowledgedSeq: 1,
          passIndex: 6,
          completedPasses: 1 << 6,
          enabledPasses: 1 << 6,
          passProgress: [0, 0, 0, 0, 0, 0, 254, 0, 0, 0, 0, 0, 0],
          width: 4,
          height: 4,
          centerX: 0,
          centerY: 0,
          scaleInv: 1,
        }),
      ),
    );
    for (const badPaddingShift of [8, 16, 24]) {
      const paddedWords = new Uint32Array(
        buildTestFrameBuffer({
          frameSeq: 1,
          renderId: 1,
          acknowledgedSeq: 1,
          passIndex: 12,
          completedPasses: 1 << 12,
          enabledPasses: 1 << 12,
          passProgress: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255],
          width: 4,
          height: 4,
          centerX: 0,
          centerY: 0,
          scaleInv: 1,
        }),
      );
      paddedWords[FRAME_PASS_PROGRESS_OFFSET_WORDS + 3] =
        ((paddedWords[FRAME_PASS_PROGRESS_OFFSET_WORDS + 3] ?? 0) | (1 << badPaddingShift)) >>> 0;
      assert.throws(() => decodeFrame(paddedWords.buffer), /padding bytes must be zero/u);
    }
    const shiftedWords = new Uint32Array(FRAME_HEADER_WORDS + 4);
    const sampleWords = new Uint32Array(
      buildTestFrameBuffer({
        frameSeq: 5,
        renderId: 2,
        acknowledgedSeq: 3,
        passIndex: 6,
        completedPasses: 0b11_1111,
        enabledPasses: 0b111_1111,
        passProgress: [255, 255, 255, 255, 255, 255, 99, 0, 0, 0, 0, 0, 0],
        width: 8,
        height: 6,
        centerX: -0.5,
        centerY: 0.25,
        scaleInv: 0.125,
        rotation: 0.5,
      }),
    );
    shiftedWords.set(sampleWords, 4);
    const shiftedHeader = decodeFrameHeader(shiftedWords, 4);
    assert.equal(shiftedHeader.frameSeq, 5);
    assert.equal(shiftedHeader.passIndex, 6);
    assert.deepEqual(
      shiftedHeader.passProgress,
      [255, 255, 255, 255, 255, 255, 99, 0, 0, 0, 0, 0, 0],
    );
    assert.deepEqual(shiftedHeader.viewportPose, {
      centerX: -0.5,
      centerY: 0.25,
      scaleInv: 0.125,
      rotation: 0.5,
    });
    assert.throws(() => encodeFrameAck(-1));
    assert.throws(() => encodeFrameAck(0x1_0000_0000));
    assert.throws(() => unpackTileStep(((7 << TILE_STEP_SHIFT) | 64) >>> 0));
    for (const step of [1, 2, 4, 8, 16, 32, 64]) {
      const packed = packTestTileWidth(3_840, step);
      assert.equal(unpackTileWidth(packed), 3_840);
      assert.equal(unpackTileStep(packed), step);
    }
  });

  void it("exposes canonical ActiveWorker/OverlayRect offsets, checked word reads, and packed worker/pass fields", () => {
    assert.deepEqual(
      [
        ACTIVE_WORKER_OFFSET.packed,
        ACTIVE_WORKER_OFFSET.taskId,
        ACTIVE_WORKER_OFFSET.cursorX,
        ACTIVE_WORKER_OFFSET.cursorY,
        ACTIVE_WORKER_OFFSET.boundsX,
        ACTIVE_WORKER_OFFSET.boundsY,
        ACTIVE_WORKER_OFFSET.boundsWidth,
        ACTIVE_WORKER_OFFSET.boundsHeight,
      ],
      [0, 1, 2, 3, 4, 5, 6, 7],
    );
    assert.equal(ACTIVE_WORKER_OFFSET.boundsHeight + 1, ACTIVE_WORKER_WORDS);
    assert.deepEqual(
      [
        OVERLAY_RECT_OFFSET.packed,
        OVERLAY_RECT_OFFSET.x,
        OVERLAY_RECT_OFFSET.y,
        OVERLAY_RECT_OFFSET.width,
        OVERLAY_RECT_OFFSET.height,
      ],
      [0, 1, 2, 3, 4],
    );
    assert.equal(OVERLAY_RECT_OFFSET.height + 1, OVERLAY_RECT_WORDS);

    const words = new Uint32Array([42, (7 << 16) | 13]);
    assert.equal(readTelemetryWord(words, 0), 42);
    assert.equal(unpackWorkerId(readTelemetryWord(words, 1)), 13);
    assert.equal(unpackPassIndex(readTelemetryWord(words, 1)), 7);
    assert.throws(() => readTelemetryWord(words, 2));

    assert.equal(
      isFrameSettled({ acknowledgedSeq: 5, completedPasses: 48, enabledPasses: 48 }, 5),
      true,
    );
    assert.equal(
      isFrameSettled({ acknowledgedSeq: 4, completedPasses: 48, enabledPasses: 48 }, 5),
      false,
    );
    assert.equal(
      isFrameSettled({ acknowledgedSeq: 5, completedPasses: 16, enabledPasses: 48 }, 5),
      false,
    );
  });

  void it("round-trips arbitrary valid multi-tile binary frames and acknowledgments", () => {
    const u32Arbitrary = fc.integer({ min: 0, max: 0xffff_ffff });
    const frameArbitrary = fc.record({
      frameSeq: u32Arbitrary,
      renderId: u32Arbitrary,
      acknowledgedSeq: u32Arbitrary,
      passIndex: fc.integer({ min: 0, max: PASS_COUNT - 1 }),
      enabledPasses: fc.integer({ min: 1, max: (1 << PASS_COUNT) - 1 }),
      passProgressRaw: fc.array(fc.integer({ min: 0, max: 255 }), {
        minLength: PASS_COUNT,
        maxLength: PASS_COUNT,
      }),
      width: fc.integer({ min: 4, max: 16 }),
      height: fc.integer({ min: 4, max: 16 }),
      centerX: fc.double({ min: -100, max: 100, noNaN: true }),
      centerY: fc.double({ min: -100, max: 100, noNaN: true }),
      scaleInv: fc.double({ min: 1e-12, max: 10, noNaN: true }),
      rotation: fc.double({ min: -Math.PI, max: Math.PI, noNaN: true }),
      surfaceEpoch: fc.integer({ min: 1, max: 0xffff_ffff }),
      panX: fc.integer({ min: -1_000_000, max: 1_000_000 }),
      panY: fc.integer({ min: -1_000_000, max: 1_000_000 }),
      workers: fc.array(
        fc.tuple(
          u32Arbitrary,
          u32Arbitrary,
          u32Arbitrary,
          u32Arbitrary,
          u32Arbitrary,
          u32Arbitrary,
          u32Arbitrary,
          u32Arbitrary,
        ),
        {
          maxLength: 3,
        },
      ),
      splits: fc.array(
        fc.tuple(u32Arbitrary, u32Arbitrary, u32Arbitrary, u32Arbitrary, u32Arbitrary),
        { maxLength: 3 },
      ),
      completed: fc.array(
        fc.tuple(u32Arbitrary, u32Arbitrary, u32Arbitrary, u32Arbitrary, u32Arbitrary),
        { maxLength: 3 },
      ),
      tileCount: fc.integer({ min: 0, max: 3 }),
      tileStep: fc.constantFrom(1, 2, 4, 8, 16, 32, 64),
    });

    fc.assert(
      fc.property(frameArbitrary, spec => {
        const tiles: GoldenTile[] = [];
        for (let t = 0; t < spec.tileCount; t += 1) {
          const w = Math.min(5, spec.width);
          const h = Math.min(5, spec.height);
          const x = t % (spec.width - w + 1);
          const y = t % (spec.height - h + 1);
          const gridLen = Math.ceil(w / spec.tileStep) * Math.ceil(h / spec.tileStep);
          const pixels = Array.from(
            { length: gridLen },
            (_, i) => (0xff00_0000 | (t * 8 + i)) >>> 0,
          );
          tiles.push({ x, y, width: w, height: h, step: spec.tileStep, pixels });
        }

        const completedPasses = spec.enabledPasses & ((1 << spec.passIndex) - 1);
        const passProgress = spec.passProgressRaw.map((value, index) => {
          const bit = 1 << index;
          if ((spec.enabledPasses & bit) === 0) return 0;
          if ((completedPasses & bit) !== 0) return 255;
          return value;
        });
        const buffer = buildTestFrameBuffer({
          frameSeq: spec.frameSeq,
          renderId: spec.renderId,
          acknowledgedSeq: spec.acknowledgedSeq,
          passIndex: spec.passIndex,
          completedPasses,
          enabledPasses: spec.enabledPasses,
          passProgress,
          width: spec.width,
          height: spec.height,
          centerX: spec.centerX,
          centerY: spec.centerY,
          scaleInv: spec.scaleInv,
          rotation: spec.rotation,
          surfaceEpoch: spec.surfaceEpoch,
          panX: spec.panX,
          panY: spec.panY,
          workers: spec.workers.flat(),
          splits: spec.splits.flat(),
          completed: spec.completed.flat(),
          tiles,
        });

        const decoded = decodeFrame(buffer);
        assert.equal(decoded.frameSeq, spec.frameSeq);
        assert.equal(decoded.renderId, spec.renderId);
        assert.equal(decoded.acknowledgedSeq, spec.acknowledgedSeq);
        assert.equal(decoded.passIndex, spec.passIndex);
        assert.equal(decoded.completedPasses, completedPasses);
        assert.equal(decoded.enabledPasses, spec.enabledPasses);
        assert.deepEqual(decoded.passProgress, passProgress);
        assert.equal(Object.is(decoded.viewportPose.centerX, spec.centerX), true);
        assert.equal(Object.is(decoded.viewportPose.centerY, spec.centerY), true);
        assert.equal(Object.is(decoded.viewportPose.scaleInv, spec.scaleInv), true);
        assert.equal(Object.is(decoded.viewportPose.rotation, spec.rotation), true);
        assert.equal(decoded.surfaceEpoch, spec.surfaceEpoch);
        assert.equal(decoded.panX, spec.panX);
        assert.equal(decoded.panY, spec.panY);
        assert.deepEqual([...decoded.workers], spec.workers.flat());
        assert.deepEqual([...decoded.splits], spec.splits.flat());
        assert.deepEqual([...decoded.completed], spec.completed.flat());
        assert.equal(decoded.tiles.length, tiles.length);
        assert.equal(new DataView(encodeFrameAck(spec.frameSeq)).getUint32(0, true), spec.frameSeq);
      }),
      { numRuns: 64 },
    );
  });
});
