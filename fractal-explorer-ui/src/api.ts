// TODO: consider moving these to another file
export const MSG_TYPE_RESIZE = "0"
export const MSG_TYPE_PAN = "1"
export const MSG_TYPE_ZOOM = "2"
export const MSG_TYPE_SETTINGS = "3"
export const MSG_TYPE_INIT = "4"

export interface Resize {
  type: typeof MSG_TYPE_RESIZE
  width: number
  height: number
}

export interface Pan {
  type: typeof MSG_TYPE_PAN
  dx: number
  dy: number
}

export interface Zoom {
  type: typeof MSG_TYPE_ZOOM
  x: number
  y: number
  delta: number
}

export type FractalDescriptor = { fractal: "julia"; cx: number; cy: number } | { fractal: "mandelbrot" }

// TODO make general settings or shared setting to encapsulate maxIterations etc
export type Settings = {
  type: typeof MSG_TYPE_SETTINGS
  maxIterations: number
} & FractalDescriptor

export type ClientMessage = Resize | Pan | Zoom | Settings

export interface Init {
  type: typeof MSG_TYPE_INIT
  canvas: OffscreenCanvas
}

export type WorkerMessage = Init | ClientMessage
