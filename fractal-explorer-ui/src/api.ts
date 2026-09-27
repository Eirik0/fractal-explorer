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

export interface RenderSettings {
  maxIterations: number;
}

export type Settings = {
  type: typeof Message.SETTINGS;
} & FractalDescriptor
  & RenderSettings;

export type ClientMessage = Resize | Pan | Zoom | Settings;

export interface Init {
  type: typeof Message.INIT;
  canvas: OffscreenCanvas;
}

export type WorkerMessage = Init | ClientMessage;
