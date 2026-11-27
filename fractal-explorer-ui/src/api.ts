import * as Fractal from "./fractal.types";
import * as Message from "./message.types";

export interface Resize {
  type: typeof Message.RESIZE;
  width: number;
  height: number;
}

export interface Pan {
  type: typeof Message.PAN;
  dx: number;
  dy: number;
}

export interface Zoom {
  type: typeof Message.ZOOM;
  x: number;
  y: number;
  delta: number;
}

export type FractalDescriptor =
  | { fractal: typeof Fractal.JULIA; cx: number; cy: number }
  | { fractal: typeof Fractal.MANDELBROT };

export type FractalSettings = {
  type: typeof Message.FRACTAL_SETTINGS;
} & FractalDescriptor;

export interface RenderSettings {
  type: typeof Message.RENDER_SETTINGS;
  maxIterations: number;
}

export interface ColorStep {
  r: number;
  g: number;
  b: number;
  steps: number;
}

export interface ColorSettings {
  type: typeof Message.COLOR_SETTINGS;
  palette: ColorStep[];
}

export interface ThreadSettings {
  type: typeof Message.THREAD_SETTINGS;
  threadCount: number;
}

export interface ResetView {
  type: typeof Message.RESET_VIEW;
}

export interface IndicatorSettings {
  type: typeof Message.INDICATOR_SETTINGS;
  renderIndicator: boolean;
}

export type ClientMessage =
  | Resize
  | Pan
  | Zoom
  | FractalSettings
  | RenderSettings
  | ColorSettings
  | ThreadSettings
  | ResetView
  | IndicatorSettings;

export interface Init {
  type: typeof Message.INIT;
  canvas: OffscreenCanvas;
}

export type WorkerMessage = Init | ClientMessage;

export interface ThreadConfig {
  maxThreads: number;
  threadCount: number;
}

export interface ServerInit {
  threads: ThreadConfig;
  fractal: FractalDescriptor;
  maxIterations: number;
  palette: ColorStep[];
  renderIndicator: boolean;
}
