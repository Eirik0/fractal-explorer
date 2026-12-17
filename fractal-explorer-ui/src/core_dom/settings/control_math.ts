export function quantizeLogSliderValue(sliderExponent: number, min: number, max: number): number {
  const raw = 10 ** sliderExponent;
  const magnitude = 10 ** Math.max(0, Math.floor(Math.log10(raw)) - 1);
  return clampNumber(Math.round(raw / magnitude) * magnitude, min, max);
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
