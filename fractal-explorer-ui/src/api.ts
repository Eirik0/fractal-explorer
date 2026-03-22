export interface Resize {
  type: "resize"
  width: number
  height: number
}

export interface Pan {
  type: "pan"
  dx: number
  dy: number
}

export interface Zoom {
  type: "zoom"
  x: number
  y: number
  delta: number
}

export type FractalDescriptor = { fractal: "julia"; cx: number; cy: number } | { fractal: "mandelbrot" }

// TODO make general settings or shared setting to encapsulate maxIterations etc
export type Settings = {
  type: "settings"
  maxIterations: number
} & FractalDescriptor

export type ClientMessage = Resize | Pan | Zoom | Settings
