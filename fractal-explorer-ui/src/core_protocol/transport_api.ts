export const OVERLAY_COLOR_MONOCHROME = "monochrome";
export const OVERLAY_COLOR_THREAD = "thread";
export const OVERLAY_COLOR_PASS = "pass";

export const MIN_OVERLAY_FADE_MS = 0;
export const MAX_OVERLAY_FADE_MS = 4000;
export const DEFAULT_OVERLAY_FADE_MS = 550;

export type OverlayColorMode =
  | typeof OVERLAY_COLOR_MONOCHROME
  | typeof OVERLAY_COLOR_THREAD
  | typeof OVERLAY_COLOR_PASS;

export interface OverlayResize {
  readonly width: number;
  readonly height: number;
  readonly pixelRatio: number;
}

export interface ViewportPose {
  readonly centerX: number;
  readonly centerY: number;
  readonly scaleInv: number;
  readonly rotation: number;
}

export interface ViewportTelemetry {
  readonly pose: ViewportPose;
  readonly width: number;
  readonly height: number;
}

export type RenderProgressState =
  | {
      readonly phase: "empty";
      readonly active: boolean;
    }
  | {
      readonly phase: "restarting";
      readonly active: boolean;
      readonly enabledPasses: number;
    }
  | {
      readonly phase: "progress";
      readonly active: boolean;
      readonly passIndex: number;
      readonly completedPasses: number;
      readonly enabledPasses: number;
      readonly passProgress: readonly number[];
    };

export interface RenderStatusSnapshot {
  readonly progress: RenderProgressState;
  readonly viewport?: ViewportTelemetry | undefined;
}

export interface IndicatorSettings {
  readonly highContrast: boolean;
  readonly renderIndicator: boolean;
  readonly cursorTrails: boolean;
  readonly activeRegions: boolean;
  readonly splitIndicator: boolean;
  readonly completionIndicator: boolean;
  readonly colorMode: OverlayColorMode;
  readonly fadeDurationMs: number;
}
