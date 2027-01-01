import assert from "node:assert/strict";

import { type Page } from "playwright-core";

const GRID_COLUMNS = 16;
const GRID_ROWS = 12;
const CLIP_INSET_RATIO = 0.16;
const COLOR_BUCKET_SHIFT = 4;
const MIN_DISTINCT_BUCKETS = 6;
const PIXEL_DIFF_CHANNEL_THRESHOLD = 10;
const NON_BLACK_CHANNEL_THRESHOLD = 4;
const SHIFT_HUD_TOP_CLEARANCE_PX = 96;
const SHIFT_HUD_BOTTOM_CLEARANCE_PX = 112;
const SHIFT_EDGE_INSET_PX = 16;
const SHIFT_EXACT_CHANNEL_TOLERANCE = 3;
const SHIFT_DIFF_CHANNEL_THRESHOLD = 12;

export interface CompositorSample {
  readonly width: number;
  readonly height: number;
  readonly sampleCount: number;
  readonly nonBlackCount: number;
  readonly distinctColorBuckets: number;
  readonly rgbSamples: readonly number[];
}

export interface ShiftedReprojectionAnalysis {
  readonly comparedPixels: number;
  readonly shiftedMatchRatio: number;
  readonly stationaryChangedRatio: number;
  readonly overlapMagentaPixels: number;
}

export interface StageCoverageAnalysis {
  readonly sampledPixels: number;
  readonly magentaPixels: number;
  readonly nonBlackPixels: number;
}

interface RawDecodedGrid {
  readonly width: number;
  readonly height: number;
  readonly rgbSamples: readonly number[];
}

export async function captureViewportSample(page: Page): Promise<CompositorSample> {
  const stageBox = await page.locator("#viewport-stage").boundingBox();
  assert.ok(
    stageBox && stageBox.width >= 100 && stageBox.height >= 100,
    "Expected #viewport-stage to have a valid layout bounding box",
  );

  // Clip the interior region away from top HUD triggers and the bottom status dock so pixel checks
  // observe pure composited fractal output.
  const insetX = Math.floor(stageBox.width * CLIP_INSET_RATIO);
  const insetY = Math.floor(stageBox.height * CLIP_INSET_RATIO);
  const clip = {
    x: Math.floor(stageBox.x + insetX),
    y: Math.floor(stageBox.y + insetY),
    width: Math.max(32, Math.floor(stageBox.width - insetX * 2)),
    height: Math.max(32, Math.floor(stageBox.height - insetY * 2)),
  };

  const pngBytes = await page.screenshot({ clip, type: "png" });
  const rawGrid = await decodePngGridSample(page, pngBytes);
  return summarizeDecodedGrid(rawGrid);
}

export function assertNonBlankFractalSample(sample: CompositorSample, label: string): void {
  assert.ok(
    sample.sampleCount === GRID_COLUMNS * GRID_ROWS,
    `${label}: unexpected pixel sample count ${sample.sampleCount.toString()}`,
  );
  assert.ok(
    sample.nonBlackCount > Math.floor(sample.sampleCount * 0.25),
    `${label}: viewport appears blank (${sample.nonBlackCount.toString()}/${sample.sampleCount.toString()} non-black samples)`,
  );
  assert.ok(
    sample.distinctColorBuckets >= MIN_DISTINCT_BUCKETS,
    `${label}: expected multi-color fractal output, found only ${sample.distinctColorBuckets.toString()} distinct color buckets`,
  );
}

export function computeChangedSampleRatio(
  before: CompositorSample,
  after: CompositorSample,
): number {
  assert.equal(
    before.rgbSamples.length,
    after.rgbSamples.length,
    "Compositor samples must have matching lengths",
  );
  let changed = 0;
  for (let offset = 0; offset < before.rgbSamples.length; offset += 3) {
    if (isSampleRgbDifferent(before.rgbSamples, after.rgbSamples, offset)) {
      changed += 1;
    }
  }
  return changed / before.sampleCount;
}

export async function captureStagePng(page: Page): Promise<Buffer> {
  const stageBox = await page.locator("#viewport-stage").boundingBox();
  assert.ok(
    stageBox && stageBox.width >= 100 && stageBox.height >= 100,
    "Expected #viewport-stage to have a valid layout bounding box",
  );
  return page.screenshot({
    clip: {
      x: Math.floor(stageBox.x),
      y: Math.floor(stageBox.y),
      width: Math.floor(stageBox.width),
      height: Math.floor(stageBox.height),
    },
    type: "png",
  });
}

interface StridedRgbSurface {
  readonly width: number;
  readonly height: number;
  readonly stride: number;
  readonly rgb: Uint8Array;
}

const SHIFT_SAMPLE_STRIDE = 2;

export interface ShiftedStageCompareOptions {
  readonly shiftX: number;
  readonly shiftY: number;
  readonly leftMarginClearancePx?: number;
}

/**
 * Compares two full-stage PNG screenshots across the HUD-free interior band to verify exact
 * shifted reprojection alignment (`after(x + shiftX, y + shiftY) ~= before(x, y)`) and zero
 * magenta alpha-bleed in the overlapping region.
 */
export async function analyzeShiftedStageScreenshots(
  page: Page,
  beforePng: Buffer,
  afterPng: Buffer,
  options: ShiftedStageCompareOptions,
): Promise<ShiftedReprojectionAnalysis> {
  const { shiftX, shiftY, leftMarginClearancePx = SHIFT_EDGE_INSET_PX } = options;
  const [before, after] = await Promise.all([
    decodePngStridedRgb(page, beforePng, SHIFT_SAMPLE_STRIDE),
    decodePngStridedRgb(page, afterPng, SHIFT_SAMPLE_STRIDE),
  ]);
  return compareOverlapRegion(before, after, shiftX, shiftY, leftMarginClearancePx);
}

/**
 * Inspects the full HUD-free interior band (including dragged borders, excluding HUD panels) to
 * verify zero unpainted magenta canvas-backdrop holes and non-blank fractal coverage.
 */
export async function analyzeStageCoverage(
  page: Page,
  stagePng: Buffer,
  leftMarginClearancePx: number = SHIFT_EDGE_INSET_PX,
): Promise<StageCoverageAnalysis> {
  const surface = await decodePngStridedRgb(page, stagePng, SHIFT_SAMPLE_STRIDE);
  const stride = surface.stride;
  const fullWidth = surface.width * stride;
  const fullHeight = surface.height * stride;
  const minY = SHIFT_HUD_TOP_CLEARANCE_PX;
  const maxY = fullHeight - SHIFT_HUD_BOTTOM_CLEARANCE_PX;
  const minX = leftMarginClearancePx;
  const maxX = fullWidth - SHIFT_EDGE_INSET_PX;

  let sampledPixels = 0;
  let magentaPixels = 0;
  let nonBlackPixels = 0;
  for (let y = alignDown(minY, stride); y < maxY; y += stride) {
    const sampleY = y / stride;
    for (let x = alignDown(minX, stride); x < maxX; x += stride) {
      const sampleX = x / stride;
      const offset = (sampleY * surface.width + sampleX) * 3;
      sampledPixels += 1;
      if (isMagentaRgb(surface.rgb, offset)) {
        magentaPixels += 1;
      }
      if (!isBlackRgb(surface.rgb, offset)) {
        nonBlackPixels += 1;
      }
    }
  }
  return { sampledPixels, magentaPixels, nonBlackPixels };
}

function compareOverlapRegion(
  before: StridedRgbSurface,
  after: StridedRgbSurface,
  shiftX: number,
  shiftY: number,
  leftMarginClearancePx: number,
): {
  readonly comparedPixels: number;
  readonly shiftedMatchRatio: number;
  readonly stationaryChangedRatio: number;
  readonly overlapMagentaPixels: number;
} {
  const stride = before.stride;
  const fullWidth = Math.min(before.width, after.width) * stride;
  const fullHeight = Math.min(before.height, after.height) * stride;
  const minY = SHIFT_HUD_TOP_CLEARANCE_PX + Math.max(0, shiftY);
  const maxY = fullHeight - SHIFT_HUD_BOTTOM_CLEARANCE_PX + Math.min(0, shiftY);
  const minX = leftMarginClearancePx + Math.max(0, shiftX);
  const maxX = fullWidth - SHIFT_EDGE_INSET_PX + Math.min(0, shiftX);

  let comparedPixels = 0;
  let shiftedMatches = 0;
  let stationaryChanged = 0;
  let overlapMagentaPixels = 0;

  for (let y = alignDown(minY, stride); y < maxY; y += stride) {
    const sampleY = y / stride;
    const sourceSampleY = Math.round((y - shiftY) / stride);
    for (let x = alignDown(minX, stride); x < maxX; x += stride) {
      const sampleX = x / stride;
      const sourceSampleX = Math.round((x - shiftX) / stride);
      const afterOffset = (sampleY * after.width + sampleX) * 3;
      const sourceOffset = (sourceSampleY * before.width + sourceSampleX) * 3;
      const stationaryOffset = (sampleY * before.width + sampleX) * 3;
      comparedPixels += 1;
      if (isMagentaRgb(after.rgb, afterOffset)) {
        overlapMagentaPixels += 1;
      }
      if (
        maxRgbDelta(before.rgb, sourceOffset, after.rgb, afterOffset)
        <= SHIFT_EXACT_CHANNEL_TOLERANCE
      ) {
        shiftedMatches += 1;
      }
      if (
        maxRgbDelta(before.rgb, stationaryOffset, after.rgb, afterOffset)
        >= SHIFT_DIFF_CHANNEL_THRESHOLD
      ) {
        stationaryChanged += 1;
      }
    }
  }

  return {
    comparedPixels,
    shiftedMatchRatio: comparedPixels > 0 ? shiftedMatches / comparedPixels : 0,
    stationaryChangedRatio: comparedPixels > 0 ? stationaryChanged / comparedPixels : 0,
    overlapMagentaPixels,
  };
}

function alignDown(value: number, stride: number): number {
  return Math.ceil(value / stride) * stride;
}

function isMagentaRgb(rgb: Uint8Array, offset: number): boolean {
  return (rgb[offset] ?? 0) >= 220 && (rgb[offset + 1] ?? 0) <= 35 && (rgb[offset + 2] ?? 0) >= 220;
}

function isBlackRgb(rgb: Uint8Array, offset: number): boolean {
  return (rgb[offset] ?? 0) <= 4 && (rgb[offset + 1] ?? 0) <= 4 && (rgb[offset + 2] ?? 0) <= 4;
}

function maxRgbDelta(
  left: Uint8Array,
  leftOffset: number,
  right: Uint8Array,
  rightOffset: number,
): number {
  return Math.max(
    Math.abs((left[leftOffset] ?? 0) - (right[rightOffset] ?? 0)),
    Math.abs((left[leftOffset + 1] ?? 0) - (right[rightOffset + 1] ?? 0)),
    Math.abs((left[leftOffset + 2] ?? 0) - (right[rightOffset + 2] ?? 0)),
  );
}

interface StridedDecodePayload {
  readonly base64Png: string;
  readonly sampleStride: number;
}

interface StridedDecodeResult {
  readonly width: number;
  readonly height: number;
  readonly rgbBase64: string;
}

async function decodePngStridedRgb(
  page: Page,
  pngBytes: Buffer,
  stride: number,
): Promise<StridedRgbSurface> {
  const raw = await page.evaluate(browserDecodePngStridedRgb, {
    base64Png: pngBytes.toString("base64"),
    sampleStride: stride,
  });
  return {
    width: raw.width,
    height: raw.height,
    stride,
    rgb: Uint8Array.from(Buffer.from(raw.rgbBase64, "base64")),
  };
}

async function browserDecodePngStridedRgb({
  base64Png,
  sampleStride,
}: StridedDecodePayload): Promise<StridedDecodeResult> {
  const binary = globalThis.atob(base64Png);
  const bytes = Uint8Array.from(binary, char => char.charCodeAt(0));
  const bitmap = await globalThis.createImageBitmap(new Blob([bytes], { type: "image/png" }));
  try {
    const canvas = document.createElement("canvas");
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const context = canvas.getContext("2d");
    if (!context) {
      throw new Error("Failed to acquire 2D scratch context for shift oracle");
    }
    context.drawImage(bitmap, 0, 0);
    const rgba = context.getImageData(0, 0, bitmap.width, bitmap.height).data;
    const width = Math.floor(bitmap.width / sampleStride);
    const height = Math.floor(bitmap.height / sampleStride);
    const packed = new Uint8Array(width * height * 3);
    let writeOffset = 0;
    for (let row = 0; row < height; row += 1) {
      const sourceY = row * sampleStride;
      for (let column = 0; column < width; column += 1) {
        const sourceOffset = (sourceY * bitmap.width + column * sampleStride) * 4;
        packed[writeOffset] = rgba[sourceOffset] ?? 0;
        packed[writeOffset + 1] = rgba[sourceOffset + 1] ?? 0;
        packed[writeOffset + 2] = rgba[sourceOffset + 2] ?? 0;
        writeOffset += 3;
      }
    }
    let binaryString = "";
    for (let offset = 0; offset < packed.length; offset += 8_192) {
      binaryString += String.fromCharCode(...packed.subarray(offset, offset + 8_192));
    }
    return { width, height, rgbBase64: globalThis.btoa(binaryString) };
  } finally {
    bitmap.close();
  }
}

function isSampleRgbDifferent(
  left: readonly number[],
  right: readonly number[],
  offset: number,
): boolean {
  for (let channel = 0; channel < 3; channel += 1) {
    const delta = Math.abs((left[offset + channel] ?? 0) - (right[offset + channel] ?? 0));
    if (delta >= PIXEL_DIFF_CHANNEL_THRESHOLD) {
      return true;
    }
  }
  return false;
}

function summarizeDecodedGrid(raw: RawDecodedGrid): CompositorSample {
  const buckets = new Set<number>();
  let nonBlackCount = 0;
  for (let offset = 0; offset < raw.rgbSamples.length; offset += 3) {
    const red = raw.rgbSamples[offset] ?? 0;
    const green = raw.rgbSamples[offset + 1] ?? 0;
    const blue = raw.rgbSamples[offset + 2] ?? 0;
    if (
      red > NON_BLACK_CHANNEL_THRESHOLD
      || green > NON_BLACK_CHANNEL_THRESHOLD
      || blue > NON_BLACK_CHANNEL_THRESHOLD
    ) {
      nonBlackCount += 1;
    }
    buckets.add(quantizeColorBucket(red, green, blue));
  }
  return {
    width: raw.width,
    height: raw.height,
    sampleCount: Math.floor(raw.rgbSamples.length / 3),
    nonBlackCount,
    distinctColorBuckets: buckets.size,
    rgbSamples: raw.rgbSamples,
  };
}

function quantizeColorBucket(red: number, green: number, blue: number): number {
  return (
    ((red >> COLOR_BUCKET_SHIFT) << 8)
    | ((green >> COLOR_BUCKET_SHIFT) << 4)
    | (blue >> COLOR_BUCKET_SHIFT)
  );
}

async function decodePngGridSample(page: Page, pngBytes: Buffer): Promise<RawDecodedGrid> {
  const base64Png = pngBytes.toString("base64");
  return page.evaluate(
    async ({
      encoded,
      columns,
      rows,
    }: {
      readonly encoded: string;
      readonly columns: number;
      readonly rows: number;
    }): Promise<RawDecodedGrid> => {
      const binary = globalThis.atob(encoded);
      const bytes = new Uint8Array(binary.length);
      for (let index = 0; index < binary.length; index += 1) {
        bytes[index] = binary.charCodeAt(index);
      }
      const bitmap = await globalThis.createImageBitmap(new Blob([bytes], { type: "image/png" }));
      try {
        const scratch = document.createElement("canvas");
        scratch.width = bitmap.width;
        scratch.height = bitmap.height;
        const context = scratch.getContext("2d");
        if (!context) {
          throw new Error("Failed to acquire 2D scratch context for compositor pixel oracle");
        }
        context.drawImage(bitmap, 0, 0);
        const imageData = context.getImageData(0, 0, bitmap.width, bitmap.height).data;
        const totalSamples = columns * rows;
        const rgbSamples: number[] = [];
        for (let sampleIndex = 0; sampleIndex < totalSamples; sampleIndex += 1) {
          const row = Math.floor(sampleIndex / columns);
          const column = sampleIndex % columns;
          const y = Math.min(bitmap.height - 1, Math.floor(((row + 0.5) / rows) * bitmap.height));
          const x = Math.min(
            bitmap.width - 1,
            Math.floor(((column + 0.5) / columns) * bitmap.width),
          );
          const pixelOffset = (y * bitmap.width + x) * 4;
          rgbSamples.push(
            imageData[pixelOffset] ?? 0,
            imageData[pixelOffset + 1] ?? 0,
            imageData[pixelOffset + 2] ?? 0,
          );
        }
        return { width: bitmap.width, height: bitmap.height, rgbSamples };
      } finally {
        bitmap.close();
      }
    },
    { encoded: base64Png, columns: GRID_COLUMNS, rows: GRID_ROWS },
  );
}
