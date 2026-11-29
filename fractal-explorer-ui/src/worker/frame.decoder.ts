import { assert } from "../assert.ts";

const FRAME_HEADER_WORDS = 5;
export const CURSOR_WORDS = 2;
export const SPLIT_WORDS = 4;
export const EMPTY_WORDS = new Uint32Array(0);

export interface DecodedFrame {
  readonly renderId_: number;
  readonly width_: number;
  readonly height_: number;
  readonly cursors_: Uint32Array;
  readonly splits_: Uint32Array;
  readonly pixels_: Uint32Array;
}

export function decodeFrame(data: ArrayBuffer): DecodedFrame {
  assert(data.byteLength % Uint32Array.BYTES_PER_ELEMENT === 0, "Frame buffer must be 4-byte aligned");
  const words = new Uint32Array(data);
  const [renderId, width, height, cursorCount, splitCount] = words;
  assert(
    renderId !== undefined
      && width !== undefined
      && height !== undefined
      && cursorCount !== undefined
      && splitCount !== undefined,
    "Frame buffer shorter than header",
  );

  const splitOffset = FRAME_HEADER_WORDS + cursorCount * CURSOR_WORDS;
  const pixelOffset = splitOffset + splitCount * SPLIT_WORDS;
  assert(
    width > 0 && height > 0 && pixelOffset + width * height === words.length,
    "Frame payload length does not match header dimensions",
  );

  return {
    renderId_: renderId,
    width_: width,
    height_: height,
    cursors_: cursorCount === 0 ? EMPTY_WORDS : words.slice(FRAME_HEADER_WORDS, splitOffset),
    splits_: splitCount === 0 ? EMPTY_WORDS : words.slice(splitOffset, pixelOffset),
    pixels_: words.subarray(pixelOffset),
  };
}
