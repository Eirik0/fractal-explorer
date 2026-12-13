import { assert } from "../assert.ts";

const FRAME_HEADER_WORDS = 6;
export const CURSOR_WORDS = 2;
export const SPLIT_WORDS = 4;
export const COMPLETED_WORDS = 4;
export const EMPTY_WORDS = new Uint32Array(0);

export interface FrameTelemetry {
  readonly renderId_: number;
  readonly cursors_: Uint32Array;
  readonly splits_: Uint32Array;
  readonly completed_: Uint32Array;
}

export interface DecodedFrame extends FrameTelemetry {
  readonly width_: number;
  readonly height_: number;
  readonly pixels_: Uint32Array;
}

function sliceWords(words: Uint32Array, start: number, end: number): Uint32Array {
  return start === end ? EMPTY_WORDS : words.slice(start, end);
}

export function decodeFrame(data: ArrayBuffer): DecodedFrame {
  assert(
    data.byteLength % Uint32Array.BYTES_PER_ELEMENT === 0,
    "Frame buffer must be 4-byte aligned",
  );
  const words = new Uint32Array(data);
  const [renderId, width, height, cursorCount, splitCount, completedCount] = words;
  assert(
    renderId !== undefined
      && width !== undefined
      && height !== undefined
      && cursorCount !== undefined
      && splitCount !== undefined
      && completedCount !== undefined,
    "Frame buffer shorter than header",
  );

  const splitOffset = FRAME_HEADER_WORDS + cursorCount * CURSOR_WORDS;
  const completedOffset = splitOffset + splitCount * SPLIT_WORDS;
  const pixelOffset = completedOffset + completedCount * COMPLETED_WORDS;
  assert(
    width > 0 && height > 0 && pixelOffset + width * height === words.length,
    "Frame payload length does not match header dimensions",
  );

  return {
    renderId_: renderId,
    width_: width,
    height_: height,
    cursors_: sliceWords(words, FRAME_HEADER_WORDS, splitOffset),
    splits_: sliceWords(words, splitOffset, completedOffset),
    completed_: sliceWords(words, completedOffset, pixelOffset),
    pixels_: words.subarray(pixelOffset),
  };
}
