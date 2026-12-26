import { assert } from "../../../core_protocol/assert.ts";

export interface ComplexPoint {
  readonly cx: number;
  readonly cy: number;
}

export interface NormalizedMapPoint {
  readonly x: number;
  readonly y: number;
  readonly inBounds: boolean;
}

export interface CoordinateDelta {
  readonly dx: number;
  readonly dy: number;
}

export const MANDELBROT_MAP_CENTER_X = -0.75;
export const MANDELBROT_MAP_CENTER_Y = 0;
export const MANDELBROT_MAP_SPAN = 2.8;

export const KEYBOARD_NUDGE_STEP = 0.01;
export const KEYBOARD_FINE_NUDGE_STEP = 0.001;

const ROUNDING_MAGNITUDE_LIMIT = 1e9;

export function pixelToMandelbrotPoint(
  offsetX: number,
  offsetY: number,
  width: number,
  height: number,
): ComplexPoint {
  assert(Number.isFinite(offsetX) && Number.isFinite(offsetY), "Map pointer offset must be finite");
  assert(
    Number.isFinite(width) && Number.isFinite(height) && width > 0 && height > 0,
    "Map frame dimensions must be finite and positive",
  );
  const normalizedX = clampUnit(offsetX / width);
  const normalizedY = clampUnit(offsetY / height);
  const rawCx = MANDELBROT_MAP_CENTER_X + (normalizedX - 0.5) * MANDELBROT_MAP_SPAN;
  const rawCy = MANDELBROT_MAP_CENTER_Y + (0.5 - normalizedY) * MANDELBROT_MAP_SPAN;
  return {
    cx: roundPickedCoordinate(rawCx),
    cy: roundPickedCoordinate(rawCy),
  };
}

export function mandelbrotPointToNormalized(cx: number, cy: number): NormalizedMapPoint {
  assert(Number.isFinite(cx) && Number.isFinite(cy), "Complex coordinates must be finite");
  const rawX = 0.5 + (cx - MANDELBROT_MAP_CENTER_X) / MANDELBROT_MAP_SPAN;
  const rawY = 0.5 - (cy - MANDELBROT_MAP_CENTER_Y) / MANDELBROT_MAP_SPAN;
  const inBounds = rawX >= 0 && rawX <= 1 && rawY >= 0 && rawY <= 1;
  return {
    x: clampUnit(rawX),
    y: clampUnit(rawY),
    inBounds,
  };
}

export function nudgeCoordinate(current: number, delta: number): number {
  assert(
    Number.isFinite(current) && Number.isFinite(delta),
    "Coordinate nudge inputs must be finite",
  );
  const next = current + delta;
  if (Math.abs(next) >= ROUNDING_MAGNITUDE_LIMIT) {
    return next;
  }
  return roundPickedCoordinate(next);
}

export function resolveMapArrowDelta(key: string, shiftKey: boolean): CoordinateDelta | undefined {
  const step = shiftKey ? KEYBOARD_FINE_NUDGE_STEP : KEYBOARD_NUDGE_STEP;
  switch (key) {
    case "ArrowLeft": {
      return { dx: -step, dy: 0 };
    }
    case "ArrowRight": {
      return { dx: step, dy: 0 };
    }
    case "ArrowUp": {
      return { dx: 0, dy: step };
    }
    case "ArrowDown": {
      return { dx: 0, dy: -step };
    }
    default: {
      return undefined;
    }
  }
}

function clampUnit(value: number): number {
  assert(Number.isFinite(value), "Normalized coordinate must be finite");
  return Math.min(1, Math.max(0, value));
}

function roundPickedCoordinate(value: number): number {
  const rounded = Math.round(value * 1_000_000) / 1_000_000;
  return rounded === 0 ? 0 : rounded;
}
