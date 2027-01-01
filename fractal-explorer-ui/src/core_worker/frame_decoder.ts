import { assert } from "../core_protocol/assert.ts";
import { PASS_COUNT } from "../core_protocol/protocol_api.ts";
import { type ViewportPose } from "../core_protocol/transport_api.ts";
import {
  ACTIVE_WORKER_WORDS,
  FRAME_ACK_WORDS,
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
  TILE_WIDTH_MASK,
} from "./frame_api.ts";

const POSE_WORD_COUNT = 8;
const POSE_BYTE_LENGTH = 4 * Float64Array.BYTES_PER_ELEMENT;
const FRAME_ACK_BYTE_LENGTH = FRAME_ACK_WORDS * Uint32Array.BYTES_PER_ELEMENT;
const MAX_U32 = 0xffff_ffff;
const FULL_PASS_PROGRESS = 255;
const MAX_TILE_STEP_CODE = 6;

export const ACTIVE_WORKER_OFFSET: {
  readonly packed: 0;
  readonly taskId: 1;
  readonly cursorX: 2;
  readonly cursorY: 3;
  readonly boundsX: 4;
  readonly boundsY: 5;
  readonly boundsWidth: 6;
  readonly boundsHeight: 7;
} = {
  packed: 0,
  taskId: 1,
  cursorX: 2,
  cursorY: 3,
  boundsX: 4,
  boundsY: 5,
  boundsWidth: 6,
  boundsHeight: 7,
};

export const OVERLAY_RECT_OFFSET: {
  readonly packed: 0;
  readonly x: 1;
  readonly y: 2;
  readonly width: 3;
  readonly height: 4;
} = {
  packed: 0,
  x: 1,
  y: 2,
  width: 3,
  height: 4,
};

export const EMPTY_WORDS: Uint32Array = new Uint32Array(0);
const EMPTY_TILES: readonly DecodedTile[] = [];

export interface DecodedTile {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly step: number;
  readonly pixels: Uint32Array;
}

export interface FrameTelemetry {
  readonly renderId: number;
  readonly workers: Uint32Array;
  readonly splits: Uint32Array;
  readonly completed: Uint32Array;
}

export interface FrameSettlementState {
  readonly acknowledgedSeq: number;
  readonly completedPasses: number;
  readonly enabledPasses: number;
}

export interface FrameStatusHeader extends FrameSettlementState {
  readonly passIndex: number;
  readonly passProgress: readonly number[];
  readonly width: number;
  readonly height: number;
  readonly viewportPose: ViewportPose;
}

export interface DecodedFrameHeader extends FrameStatusHeader {
  readonly frameSeq: number;
  readonly renderId: number;
  readonly surfaceEpoch: number;
  readonly panX: number;
  readonly panY: number;
  readonly workerCount: number;
  readonly splitCount: number;
  readonly completedCount: number;
  readonly tileCount: number;
}

export interface DecodedFrame extends FrameTelemetry, FrameStatusHeader {
  readonly frameSeq: number;
  readonly surfaceEpoch: number;
  readonly panX: number;
  readonly panY: number;
  readonly tiles: readonly DecodedTile[];
}

export function decodeFrame(data: ArrayBuffer): DecodedFrame {
  assert(
    data.byteLength % Uint32Array.BYTES_PER_ELEMENT === 0,
    "Frame buffer must be 4-byte aligned",
  );
  const words = new Uint32Array(data);
  const header = decodeFrameHeader(words, 0);

  const splitOffset = FRAME_HEADER_WORDS + header.workerCount * ACTIVE_WORKER_WORDS;
  const completedOffset = splitOffset + header.splitCount * OVERLAY_RECT_WORDS;
  const tileOffset = completedOffset + header.completedCount * OVERLAY_RECT_WORDS;
  assert(tileOffset <= words.length, "Frame telemetry exceeds payload length");

  const tiles = decodeTiles(words, tileOffset, header.tileCount, header.width, header.height);

  return {
    frameSeq: header.frameSeq,
    renderId: header.renderId,
    acknowledgedSeq: header.acknowledgedSeq,
    passIndex: header.passIndex,
    completedPasses: header.completedPasses,
    enabledPasses: header.enabledPasses,
    passProgress: header.passProgress,
    width: header.width,
    height: header.height,
    viewportPose: header.viewportPose,
    surfaceEpoch: header.surfaceEpoch,
    panX: header.panX,
    panY: header.panY,
    workers: sliceWords(words, FRAME_HEADER_WORDS, splitOffset),
    splits: sliceWords(words, splitOffset, completedOffset),
    completed: sliceWords(words, completedOffset, tileOffset),
    tiles,
  };
}

export function decodeFrameHeader(words: Uint32Array, wordOffset = 0): DecodedFrameHeader {
  assert(
    Number.isInteger(wordOffset)
      && wordOffset >= 0
      && wordOffset + FRAME_HEADER_WORDS <= words.length,
    "Frame buffer shorter than header",
  );

  const frameSeq = readTelemetryWord(words, wordOffset);
  const renderId = readTelemetryWord(words, wordOffset + 1);
  const acknowledgedSeq = readTelemetryWord(words, wordOffset + 2);
  const passIndex = readTelemetryWord(words, wordOffset + 3);
  const completedPasses = readTelemetryWord(words, wordOffset + 4);
  const enabledPasses = readTelemetryWord(words, wordOffset + 5);
  const width = readTelemetryWord(words, wordOffset + 6);
  const height = readTelemetryWord(words, wordOffset + 7);
  const workerCount = readTelemetryWord(words, wordOffset + 8);
  const splitCount = readTelemetryWord(words, wordOffset + 9);
  const completedCount = readTelemetryWord(words, wordOffset + 10);
  const tileCount = readTelemetryWord(words, wordOffset + 11);
  assert(width > 0 && height > 0, "Frame dimensions must be positive");
  assert(
    (completedPasses & ~enabledPasses) === 0,
    "Frame completedPasses must be a subset of enabledPasses",
  );

  const viewportPose = decodeViewportPoseFromWords(words, wordOffset + FRAME_POSE_OFFSET_WORDS);
  const passProgress = decodePassProgressFromWords(
    words,
    wordOffset + FRAME_PASS_PROGRESS_OFFSET_WORDS,
    completedPasses,
    enabledPasses,
  );
  const surfaceEpoch = readTelemetryWord(words, wordOffset + FRAME_SURFACE_EPOCH_WORD);
  assert(surfaceEpoch > 0, "Frame surfaceEpoch must be non-zero");
  const panX = readTelemetryWord(words, wordOffset + FRAME_PAN_X_WORD) | 0;
  const panY = readTelemetryWord(words, wordOffset + FRAME_PAN_Y_WORD) | 0;

  return {
    frameSeq,
    renderId,
    acknowledgedSeq,
    passIndex,
    completedPasses,
    enabledPasses,
    passProgress,
    width,
    height,
    surfaceEpoch,
    panX,
    panY,
    workerCount,
    splitCount,
    completedCount,
    tileCount,
    viewportPose,
  };
}

export function isFrameSettled(frame: FrameSettlementState, expectedSeq: number): boolean {
  return frame.acknowledgedSeq === expectedSeq && frame.completedPasses === frame.enabledPasses;
}

export function encodeFrameAck(frameSeq: number): ArrayBuffer {
  assert(
    Number.isInteger(frameSeq) && frameSeq >= 0 && frameSeq <= MAX_U32,
    "FrameAck sequence number must be an unsigned 32-bit integer",
  );
  const buffer = new ArrayBuffer(FRAME_ACK_BYTE_LENGTH);
  new DataView(buffer).setUint32(0, frameSeq, true);
  return buffer;
}

export function readTelemetryWord(words: Uint32Array, index: number): number {
  const value = words[index];
  assert(value !== undefined, "Telemetry word index out of bounds");
  return value;
}

export function unpackWorkerId(packed: number): number {
  return packed & 0xffff;
}

export function unpackPassIndex(packed: number): number {
  return packed >>> 16;
}

export function unpackTileWidth(packed: number): number {
  return packed & TILE_WIDTH_MASK;
}

export function unpackTileStep(packed: number): number {
  const code = packed >>> TILE_STEP_SHIFT;
  assert(code <= MAX_TILE_STEP_CODE, "Invalid dirty-tile step code");
  return 1 << code;
}

function decodeViewportPoseFromWords(words: Uint32Array, wordOffset: number): ViewportPose {
  assert(wordOffset + POSE_WORD_COUNT <= words.length, "ViewportPose word slice out of bounds");
  const byteOffset = words.byteOffset + wordOffset * Uint32Array.BYTES_PER_ELEMENT;
  const view = new DataView(words.buffer, byteOffset, POSE_BYTE_LENGTH);
  const centerX = view.getFloat64(0, true);
  const centerY = view.getFloat64(8, true);
  const scaleInv = view.getFloat64(16, true);
  const rotation = view.getFloat64(24, true);
  assert(
    Number.isFinite(centerX)
      && Number.isFinite(centerY)
      && Number.isFinite(scaleInv)
      && scaleInv > 0
      && Number.isFinite(rotation),
    "Frame viewportPose must contain finite coordinates, positive scaleInv, and finite rotation",
  );
  return { centerX, centerY, scaleInv, rotation };
}

function decodePassProgressFromWords(
  words: Uint32Array,
  wordOffset: number,
  completedPasses: number,
  enabledPasses: number,
): readonly number[] {
  assert(
    wordOffset + PASS_PROGRESS_WORDS <= words.length,
    "Frame passProgress word slice out of bounds",
  );
  const progress: number[] = [];
  for (let wordIndex = 0; wordIndex < PASS_PROGRESS_WORDS; wordIndex += 1) {
    const packed = readTelemetryWord(words, wordOffset + wordIndex);
    const basePass = wordIndex * 4;
    for (let byteOffset = 0; byteOffset < 4; byteOffset += 1) {
      const value = (packed >>> (byteOffset * 8)) & 0xff;
      if (basePass + byteOffset < PASS_COUNT) {
        progress.push(value);
      } else {
        assert(value === 0, "Frame passProgress padding bytes must be zero");
      }
    }
  }
  assert(progress.length === PASS_COUNT, "Decoded passProgress length must match PASS_COUNT");
  for (let passIndex = 0; passIndex < PASS_COUNT; passIndex += 1) {
    const value = progress[passIndex];
    const bit = 1 << passIndex;
    assert(
      (enabledPasses & bit) !== 0 || value === 0,
      "Disabled pass must report zero passProgress",
    );
    assert(
      (completedPasses & bit) === 0 || value === FULL_PASS_PROGRESS,
      "Completed pass must report full passProgress",
    );
  }
  return progress;
}

function decodeTiles(
  words: Uint32Array,
  startOffset: number,
  tileCount: number,
  frameWidth: number,
  frameHeight: number,
): readonly DecodedTile[] {
  if (tileCount === 0) {
    assert(startOffset === words.length, "Frame payload has trailing words after zero tiles");
    return EMPTY_TILES;
  }

  const tiles: DecodedTile[] = [];
  let cursor = startOffset;
  for (let i = 0; i < tileCount; i += 1) {
    assert(cursor + TILE_HEADER_WORDS <= words.length, "Truncated dirty-tile header");
    const x = readTelemetryWord(words, cursor);
    const y = readTelemetryWord(words, cursor + 1);
    const packedWidth = readTelemetryWord(words, cursor + 2);
    const height = readTelemetryWord(words, cursor + 3);
    const width = unpackTileWidth(packedWidth);
    const step = unpackTileStep(packedWidth);
    assert(
      width > 0 && height > 0 && x + width <= frameWidth && y + height <= frameHeight,
      "Dirty-tile bounds fall outside frame dimensions",
    );
    const gridWidth = Math.ceil(width / step);
    const gridHeight = Math.ceil(height / step);
    const pixelStart = cursor + TILE_HEADER_WORDS;
    const pixelEnd = pixelStart + gridWidth * gridHeight;
    assert(pixelEnd <= words.length, "Truncated dirty-tile pixel payload");
    tiles.push({
      x,
      y,
      width,
      height,
      step,
      pixels: words.subarray(pixelStart, pixelEnd),
    });
    cursor = pixelEnd;
  }
  assert(cursor === words.length, "Frame payload length does not match header and tile dimensions");
  return tiles;
}

function sliceWords(words: Uint32Array, start: number, end: number): Uint32Array {
  return start === end ? EMPTY_WORDS : words.slice(start, end);
}
