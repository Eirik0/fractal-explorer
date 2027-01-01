import { assert } from "./assert.ts";
import { PASS_COUNT } from "./protocol_api.ts";

export interface PassSpec {
  readonly label: string;
  readonly sampleWeight: number;
  readonly step: number;
}

// Matches Rust `PASSES` in `crates/fractal_engine/src/render/pass.rs` (`step` 64..1, `samples` 1..64).
export const PASS_SPECS: readonly PassSpec[] = [
  { label: "1/4096", sampleWeight: 1 / 4096, step: 64 },
  { label: "1/1024", sampleWeight: 1 / 1024, step: 32 },
  { label: "1/256", sampleWeight: 1 / 256, step: 16 },
  { label: "1/64", sampleWeight: 1 / 64, step: 8 },
  { label: "1/16", sampleWeight: 1 / 16, step: 4 },
  { label: "1/4", sampleWeight: 1 / 4, step: 2 },
  { label: "1x", sampleWeight: 1, step: 1 },
  { label: "4x", sampleWeight: 4, step: 1 },
  { label: "16x", sampleWeight: 16, step: 1 },
  { label: "64x", sampleWeight: 64, step: 1 },
  { label: "256x", sampleWeight: 256, step: 1 },
  { label: "1024x", sampleWeight: 1024, step: 1 },
  { label: "4096x", sampleWeight: 4096, step: 1 },
];

export const PASS_LABELS: readonly string[] = PASS_SPECS.map(spec => spec.label);
export const NATIVE_RESOLUTION_PASS_INDEX: number = PASS_SPECS.findIndex(
  spec => spec.sampleWeight === 1,
);

assert(PASS_SPECS.length === PASS_COUNT, "PASS_SPECS must match Rust PASS_COUNT");
assert(NATIVE_RESOLUTION_PASS_INDEX >= 0, "PASS_SPECS must contain the 1x native-resolution pass");
for (const [index, spec] of PASS_SPECS.entries()) {
  const expectedStep =
    index < NATIVE_RESOLUTION_PASS_INDEX ? 1 << (NATIVE_RESOLUTION_PASS_INDEX - index) : 1;
  assert(spec.step === expectedStep, "PASS_SPECS step must match Rust geometric coarse schedule");
}
