import { assert } from "../core_protocol/assert.ts";
import { COMPLETED_WORDS, CURSOR_WORDS, FRAME_HEADER_WORDS, SPLIT_WORDS } from "./frame_api.ts";

export const EMPTY_WORDS: Uint32Array = new Uint32Array(0);

export interface FrameTelemetry {
  readonly renderId: number;
  readonly cursors: Uint32Array;
  readonly splits: Uint32Array;
  readonly completed: Uint32Array;
}

export interface DecodedFrame extends FrameTelemetry {
  readonly width: number;
  readonly height: number;
  readonly pixels: Uint32Array;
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
    renderId,
    width,
    height,
    cursors: sliceWords(words, FRAME_HEADER_WORDS, splitOffset),
    splits: sliceWords(words, splitOffset, completedOffset),
    completed: sliceWords(words, completedOffset, pixelOffset),
    pixels: words.subarray(pixelOffset),
  };
}

function sliceWords(words: Uint32Array, start: number, end: number): Uint32Array {
  return start === end ? EMPTY_WORDS : words.slice(start, end);
}
