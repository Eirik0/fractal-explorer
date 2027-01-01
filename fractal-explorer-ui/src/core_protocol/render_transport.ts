import { assert } from "./assert.ts";
import { type ClientMessage } from "./protocol_api.ts";
import {
  DEFAULT_OVERLAY_FADE_MS,
  type IndicatorSettings,
  MAX_OVERLAY_FADE_MS,
  MIN_OVERLAY_FADE_MS,
  OVERLAY_COLOR_THREAD,
  type OverlayResize,
} from "./transport_api.ts";

export const DEFAULT_INDICATOR_SETTINGS: IndicatorSettings = {
  highContrast: false,
  renderIndicator: false,
  cursorTrails: false,
  activeRegions: false,
  splitIndicator: false,
  completionIndicator: false,
  colorMode: OVERLAY_COLOR_THREAD,
  fadeDurationMs: DEFAULT_OVERLAY_FADE_MS,
};

export interface RenderTransport {
  sendClientMessage(payload: ClientMessage): void;
  sendOverlayResize(resize: OverlayResize): void;
  sendIndicatorSettings(indicators: IndicatorSettings): void;
}

export function assertValidFadeDurationMs(fadeDurationMs: number): void {
  assert(
    Number.isFinite(fadeDurationMs)
      && fadeDurationMs >= MIN_OVERLAY_FADE_MS
      && fadeDurationMs <= MAX_OVERLAY_FADE_MS,
    "Overlay fadeDurationMs out of bounds",
  );
}

export function nextClientSeq(previousSeq: number): number {
  const next = (previousSeq + 1) >>> 0;
  return next === 0 ? 1 : next;
}

export function hasReachedSeq(acknowledgedSeq: number, minimumSeq: number): boolean {
  assert(minimumSeq !== 0, "hasReachedSeq requires a non-zero command sequence");
  if (acknowledgedSeq === 0) {
    return false;
  }
  return ((acknowledgedSeq - minimumSeq) | 0) >= 0;
}
