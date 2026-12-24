import { assert } from "./assert.ts";
import { PASS_COUNT } from "./protocol_api.ts";

export const PASS_LABELS: readonly string[] = [
  "1/4096",
  "1/256",
  "1/64",
  "1/16",
  "1/4",
  "1x",
  "4x",
  "16x",
  "64x",
  "256x",
  "1024x",
  "4096x",
];

assert(PASS_LABELS.length === PASS_COUNT, "PASS_LABELS must match Rust PASS_COUNT");
