import * as Fractal from "./fractal.types.ts";
import * as Message from "./message.types.ts";
import * as Strategy from "./strategy.types.ts";

export interface Resize {
  readonly type: typeof Message.RESIZE;
  readonly width: number;
  readonly height: number;
}

export interface Pan {
  readonly type: typeof Message.PAN;
  readonly dx: number;
  readonly dy: number;
}

export interface Zoom {
  readonly type: typeof Message.ZOOM;
  readonly x: number;
  readonly y: number;
  readonly delta: number;
}

export type FractalDescriptor =
  | { readonly fractal: typeof Fractal.JULIA; readonly cx: number; readonly cy: number }
  | { readonly fractal: typeof Fractal.MANDELBROT };

export type FractalSettings = {
  readonly type: typeof Message.FRACTAL_SETTINGS;
} & FractalDescriptor;

export interface RenderSettings {
  readonly type: typeof Message.RENDER_SETTINGS;
  readonly maxIterations: number;
  readonly strategy: Strategy.RenderStrategyType;
  readonly passMask: number;
}

export interface ColorStep {
  readonly r: number;
  readonly g: number;
  readonly b: number;
  readonly steps: number;
}

export interface ColorSettings {
  readonly type: typeof Message.COLOR_SETTINGS;
  readonly palette: readonly ColorStep[];
}

export interface ThreadSettings {
  readonly type: typeof Message.THREAD_SETTINGS;
  readonly threadCount: number;
}

export interface ResetView {
  readonly type: typeof Message.RESET_VIEW;
}

export interface IndicatorSettings {
  readonly type: typeof Message.INDICATOR_SETTINGS;
  readonly renderIndicator: boolean;
  readonly splitIndicator: boolean;
  readonly completionIndicator: boolean;
}

export interface OverlayResize {
  readonly type: typeof Message.OVERLAY_RESIZE;
  readonly width: number;
  readonly height: number;
  readonly pixelRatio: number;
}

export type ClientMessage =
  | Resize
  | Pan
  | Zoom
  | FractalSettings
  | RenderSettings
  | ColorSettings
  | ThreadSettings
  | ResetView;

export interface Init {
  readonly type: typeof Message.INIT;
  readonly fractalCanvas: OffscreenCanvas;
  readonly overlayCanvas: OffscreenCanvas;
  readonly pixelRatio: number;
}

export type WorkerMessage = Init | IndicatorSettings | OverlayResize | ClientMessage;

export interface ThreadConfig {
  readonly maxThreads: number;
  readonly threadCount: number;
}

export interface ServerInit {
  readonly type: typeof Message.SERVER_INIT;
  readonly threads: ThreadConfig;
  readonly fractal: FractalDescriptor;
  readonly maxIterations: number;
  readonly strategy: Strategy.RenderStrategyType;
  readonly passMask: number;
  readonly palette: readonly ColorStep[];
}

export type ServerMessage = ServerInit;
