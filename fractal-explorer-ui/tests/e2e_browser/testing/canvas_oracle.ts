import assert from "node:assert/strict";

import { type Page } from "playwright-core";

const GRID_COLUMNS = 16;
const GRID_ROWS = 12;
const CLIP_INSET_RATIO = 0.16;
const COLOR_BUCKET_SHIFT = 4;
const MIN_DISTINCT_BUCKETS = 6;
const PIXEL_DIFF_CHANNEL_THRESHOLD = 10;
const NON_BLACK_CHANNEL_THRESHOLD = 4;

export interface CompositorSample {
  readonly width: number;
  readonly height: number;
  readonly sampleCount: number;
  readonly nonBlackCount: number;
  readonly distinctColorBuckets: number;
  readonly rgbSamples: readonly number[];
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
