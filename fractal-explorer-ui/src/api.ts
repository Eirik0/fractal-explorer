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

export type ClientMessage = Resize | Pan | Zoom
