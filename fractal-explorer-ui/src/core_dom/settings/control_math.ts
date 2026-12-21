import { assert } from "../../core_protocol/assert.ts";

export function quantizeLogSliderValue(sliderExponent: number, min: number, max: number): number {
  const raw = 10 ** sliderExponent;
  const magnitude = 10 ** Math.max(0, Math.floor(Math.log10(raw)) - 1);
  return clampNumber(Math.round(raw / magnitude) * magnitude, min, max);
}

export function quantizeIntegerStep(raw: number, min: number, max: number, step: number): number {
  assert(Number.isInteger(step) && step >= 1, "Integer slider step must be a positive integer");
  if (max <= min) {
    return min;
  }
  const maxStepped = min + Math.floor((max - min) / step) * step;
  const clamped = clampNumber(raw, min, maxStepped);
  return clampNumber(min + Math.round((clamped - min) / step) * step, min, maxStepped);
}

export function stepIntegerSlider(
  current: number,
  min: number,
  max: number,
  step: number,
  direction: -1 | 1,
): number {
  assert(Number.isInteger(step) && step >= 1, "Integer slider step must be a positive integer");
  if (max <= min) {
    return min;
  }
  const maxStepped = min + Math.floor((max - min) / step) * step;
  const offset = current - min;
  if (direction > 0) {
    const next = min + (Math.floor(offset / step) + 1) * step;
    if (next > maxStepped) {
      return Math.max(maxStepped, clampNumber(current, min, max));
    }
    return clampNumber(next, min, maxStepped);
  }
  const next = min + (Math.ceil(offset / step) - 1) * step;
  return clampNumber(next, min, maxStepped);
}

export function clampNumber(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), max);
}

export function toggleBitMask(mask: number, bitIndex: number, enabled: boolean): number {
  const bit = 1 << bitIndex;
  return enabled ? mask | bit : mask & ~bit;
}

export function isSingleBitMask(mask: number): boolean {
  return mask > 0 && (mask & (mask - 1)) === 0;
}
