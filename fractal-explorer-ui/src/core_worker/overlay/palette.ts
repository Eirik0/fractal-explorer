import { assert } from "../../core_protocol/assert.ts";
import { PASS_LABELS } from "../../core_protocol/pass_labels.ts";
import { PASS_COUNT } from "../../core_protocol/protocol_api.ts";
import {
  OVERLAY_COLOR_MONOCHROME,
  OVERLAY_COLOR_PASS,
  OVERLAY_COLOR_THREAD,
  type OverlayColorMode,
} from "../../core_protocol/transport_api.ts";
import { unpackPassIndex, unpackWorkerId } from "../frame_decoder.ts";

const GOLDEN_ANGLE_DEGREES = 137.50776405003785;
const PRECOMPUTED_THREAD_COUNT = 64;
const MONOCHROME_OVERLAY_STYLE = "rgb(255 255 255)";

// Cool sky/cyan for coarse passes -> emerald at 1x -> warm gold/orange/magenta for AA passes.
const PASS_STYLES: readonly string[] = [
  "hsl(214 86% 68%)",
  "hsl(204 86% 66%)",
  "hsl(194 86% 64%)",
  "hsl(184 86% 62%)",
  "hsl(170 84% 60%)",
  "hsl(145 82% 60%)",
  "hsl(96 84% 62%)",
  "hsl(54 92% 62%)",
  "hsl(32 94% 62%)",
  "hsl(12 92% 64%)",
  "hsl(344 90% 66%)",
  "hsl(304 88% 68%)",
];

assert(PASS_STYLES.length === PASS_COUNT, "PASS_STYLES must match Rust PASS_COUNT");

const THREAD_STYLES: readonly string[] = Array.from({ length: PRECOMPUTED_THREAD_COUNT }, (_, id) =>
  computeThreadStyle(id),
);

export function resolveOverlayStyle(packed: number, colorMode: OverlayColorMode): string {
  switch (colorMode) {
    case OVERLAY_COLOR_MONOCHROME: {
      return MONOCHROME_OVERLAY_STYLE;
    }
    case OVERLAY_COLOR_THREAD: {
      const workerId = unpackWorkerId(packed);
      return THREAD_STYLES[workerId] ?? computeThreadStyle(workerId);
    }
    case OVERLAY_COLOR_PASS: {
      const passIndex = unpackPassIndex(packed);
      const style = PASS_STYLES[passIndex];
      assert(style !== undefined, "Overlay pass index out of bounds");
      return style;
    }
  }
}

export function formatWorkerBadge(workerId: number, passIndex: number): string {
  const passLabel = PASS_LABELS[passIndex];
  assert(passLabel !== undefined, "Worker pass index out of bounds");
  return `T${workerId.toString()} · ${passLabel}`;
}

function computeThreadStyle(workerId: number): string {
  const hue = (workerId * GOLDEN_ANGLE_DEGREES) % 360;
  return `hsl(${hue.toFixed(1)} 88% 66%)`;
}
