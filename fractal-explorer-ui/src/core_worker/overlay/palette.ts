import { assert } from "../../core_protocol/assert.ts";
import {
  OVERLAY_COLOR_MONOCHROME,
  OVERLAY_COLOR_PASS,
  OVERLAY_COLOR_THREAD,
  type OverlayColorMode,
} from "../../core_protocol/transport_api.ts";

const GOLDEN_ANGLE_DEGREES = 137.50776405003785;
const PRECOMPUTED_THREAD_COUNT = 64;

export const MONOCHROME_OVERLAY_STYLE = "rgb(255 255 255)";

const PASS_LABELS: readonly string[] = [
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

export function unpackWorkerId(packed: number): number {
  return packed & 0xffff;
}

export function unpackPassIndex(packed: number): number {
  return packed >>> 16;
}

function computeThreadStyle(workerId: number): string {
  const hue = (workerId * GOLDEN_ANGLE_DEGREES) % 360;
  return `hsl(${hue.toFixed(1)} 88% 66%)`;
}
