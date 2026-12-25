import { assert } from "../../core_protocol/assert.ts";
import {
  DEFAULT_INDICATOR_SETTINGS,
  assertValidFadeDurationMs,
} from "../../core_protocol/render_transport.ts";
import { type IndicatorSettings } from "../../core_protocol/transport_api.ts";
import { ACTIVE_WORKER_WORDS, NO_CURSOR_COORD, OVERLAY_RECT_WORDS } from "../frame_api.ts";
import {
  ACTIVE_WORKER_OFFSET,
  type FrameTelemetry,
  OVERLAY_RECT_OFFSET,
  readTelemetryWord,
} from "../frame_decoder.ts";
import { resolveOverlayStyle } from "./palette.ts";
import {
  MAX_TRAIL_SAMPLES,
  OverlayState,
  type ReadonlyWorkerTrailRing,
  computeFade,
} from "./state.ts";

const FULL_CIRCLE_RADIANS = Math.PI * 2;
const TRAIL_BAND_COUNT = 8;

const CURSOR_RADIUS_PX = 3.5;
const CURSOR_RING_ALPHA = 0.95;

const HIGH_CONTRAST_STYLE = "rgb(0 0 0)";
const HIGH_CONTRAST_BACKDROP_ALPHA = 0.8;
const HIGH_CONTRAST_BRIGHT_ALPHA = 1;
const HIGH_CONTRAST_BACKDROP_WIDTH_MULTIPLIER = 3;

const TRAIL_MAX_ALPHA = 0.9;
const ACTIVE_BORDER_ALPHA = 0.75;
const COMPLETION_FILL_MAX_ALPHA = 0.22;
const COMPLETION_BORDER_MAX_ALPHA = 0.8;
const SPLIT_BORDER_MAX_ALPHA = 0.95;

interface RectBorderSource {
  readonly words: Uint32Array;
  readonly offsets: readonly number[];
  readonly fieldOffset: number;
}

interface BorderPaint {
  readonly style: string;
  readonly alpha: number;
  readonly fade: number;
}

interface DrawViewport {
  readonly scaleX: number;
  readonly scaleY: number;
  readonly pixelRatio: number;
  readonly hairlineWidth: number;
}

interface LayerVisibility {
  readonly completions: boolean;
  readonly activeRegions: boolean;
  readonly splits: boolean;
  readonly trails: boolean;
  readonly cursors: boolean;
}

interface TrailStyleBucket {
  readonly bands: readonly number[][];
  active: boolean;
}

export class OverlayRenderer {
  readonly #canvas: OffscreenCanvas;
  readonly #context: OffscreenCanvasRenderingContext2D;
  readonly #state = new OverlayState();
  readonly #styleBuckets = new Map<string, number[]>();
  readonly #activeStyles: string[] = [];
  readonly #trailStyleBands = new Map<string, TrailStyleBucket>();
  readonly #activeTrailStyles: string[] = [];
  readonly #thinRects: number[] = [];
  readonly #innerBorderRects: number[] = [];

  #pixelRatio: number;
  #hasContent = false;
  #indicators: IndicatorSettings = DEFAULT_INDICATOR_SETTINGS;

  constructor(canvas: OffscreenCanvas, pixelRatio: number) {
    const context = canvas.getContext("2d");
    assert(context, "Failed to get 2D overlay rendering context");
    this.#canvas = canvas;
    this.#context = context;
    this.#pixelRatio = pixelRatio;
  }

  public setIndicators(indicators: IndicatorSettings): void {
    assertValidFadeDurationMs(indicators.fadeDurationMs);
    this.#indicators = { ...indicators };
    if (this.#indicators.fadeDurationMs === 0) {
      this.#state.clearFades();
      return;
    }
    if (!this.#indicators.cursorTrails) {
      this.#state.clearTrails();
    }
    if (!this.#indicators.splitIndicator) {
      this.#state.clearSplits();
    }
    if (!this.#indicators.completionIndicator) {
      this.#state.clearCompletions();
    }
  }

  public resize(width: number, height: number, pixelRatio: number): boolean {
    const dimensionsChanged = this.#canvas.width !== width || this.#canvas.height !== height;
    if (!dimensionsChanged && this.#pixelRatio === pixelRatio) return false;
    if (dimensionsChanged) {
      this.#canvas.width = width;
      this.#canvas.height = height;
      this.#hasContent = false;
    }
    this.#pixelRatio = pixelRatio;
    return true;
  }

  public clear(): void {
    this.#state.clear();
  }

  public updateTelemetry(telemetry: FrameTelemetry, now: number): void {
    this.#state.update(telemetry, now, this.#indicators.fadeDurationMs, {
      trails: this.#indicators.cursorTrails,
      splits: this.#indicators.splitIndicator,
      completions: this.#indicators.completionIndicator,
    });
  }

  public render(now: number, fractalWidth: number, fractalHeight: number): boolean {
    this.#state.prune(now, this.#indicators.fadeDurationMs);
    const layers = this.#computeLayerVisibility();
    if (hasVisibleLayer(layers)) {
      this.#draw(
        now,
        {
          scaleX: this.#canvas.width / fractalWidth,
          scaleY: this.#canvas.height / fractalHeight,
          pixelRatio: this.#pixelRatio,
          hairlineWidth: Math.max(1, Math.round(this.#pixelRatio)),
        },
        layers,
      );
      this.#hasContent = true;
    } else if (this.#hasContent) {
      this.#context.clearRect(0, 0, this.#canvas.width, this.#canvas.height);
      this.#hasContent = false;
    }
    return layers.splits || layers.completions || layers.trails;
  }

  #computeLayerVisibility(): LayerVisibility {
    return {
      completions: this.#indicators.completionIndicator && this.#state.completionBatches.length > 0,
      activeRegions: this.#indicators.activeRegions && this.#state.workers.length > 0,
      splits: this.#indicators.splitIndicator && this.#state.splitBatches.length > 0,
      trails: this.#indicators.cursorTrails && this.#state.hasDrawableTrails,
      cursors: this.#indicators.renderIndicator && this.#state.hasAnyCursor,
    };
  }

  #draw(now: number, viewport: DrawViewport, layers: LayerVisibility): void {
    this.#context.clearRect(0, 0, this.#canvas.width, this.#canvas.height);
    if (layers.completions) this.#drawCompletions(now, viewport);
    if (layers.activeRegions) this.#drawActiveRegions(viewport);
    if (layers.splits) this.#drawSplits(now, viewport);
    if (layers.trails) this.#drawTrails(now, viewport);
    if (layers.cursors) this.#drawCursors(viewport);
    this.#context.globalAlpha = 1;
  }

  #drawCompletions(now: number, viewport: DrawViewport): void {
    const fadeMs = this.#indicators.fadeDurationMs;

    for (const batch of this.#state.completionBatches) {
      const fade = computeFade(now, batch.createdAt, fadeMs);
      this.#bucketOverlayRects(batch.coords);
      for (const style of this.#activeStyles) {
        const offsets = this.#requireBucket(style);
        this.#traceIndexedFillRects(batch.coords, offsets, viewport);
        this.#context.fillStyle = style;
        this.#context.globalAlpha = COMPLETION_FILL_MAX_ALPHA * fade;
        this.#context.fill();
        this.#drawHairlineBorders(
          { words: batch.coords, offsets, fieldOffset: OVERLAY_RECT_OFFSET.x },
          viewport,
          { style, alpha: COMPLETION_BORDER_MAX_ALPHA, fade },
        );
      }
    }
  }

  #drawActiveRegions(viewport: DrawViewport): void {
    const workers = this.#state.workers;
    this.#bucketActiveWorkers(workers, false);
    for (const style of this.#activeStyles) {
      const offsets = this.#requireBucket(style);
      this.#drawHairlineBorders(
        { words: workers, offsets, fieldOffset: ACTIVE_WORKER_OFFSET.boundsX },
        viewport,
        { style, alpha: ACTIVE_BORDER_ALPHA, fade: 1 },
      );
    }
  }

  #drawSplits(now: number, viewport: DrawViewport): void {
    const fadeMs = this.#indicators.fadeDurationMs;

    for (const batch of this.#state.splitBatches) {
      const fade = computeFade(now, batch.createdAt, fadeMs);
      this.#bucketOverlayRects(batch.coords);
      for (const style of this.#activeStyles) {
        const offsets = this.#requireBucket(style);
        this.#drawHairlineBorders(
          { words: batch.coords, offsets, fieldOffset: OVERLAY_RECT_OFFSET.x },
          viewport,
          { style, alpha: SPLIT_BORDER_MAX_ALPHA, fade },
        );
      }
    }
  }

  #drawTrails(now: number, viewport: DrawViewport): void {
    const fadeMs = this.#indicators.fadeDurationMs;
    this.#context.lineCap = "round";
    this.#activeTrailStyles.length = 0;
    for (const ring of this.#state.trails.values()) {
      this.#collectRingTrailSegments(ring, now, fadeMs, viewport);
    }
    for (const style of this.#activeTrailStyles) {
      const entry = this.#trailStyleBands.get(style);
      assert(entry !== undefined, "Active trail style bucket missing");
      this.#flushTrailBands(entry.bands, style, viewport.hairlineWidth);
      entry.active = false;
    }
    this.#activeTrailStyles.length = 0;
  }

  #collectRingTrailSegments(
    ring: ReadonlyWorkerTrailRing,
    now: number,
    fadeMs: number,
    viewport: DrawViewport,
  ): void {
    if (ring.length < 2) {
      return;
    }
    const colorMode = this.#indicators.colorMode;
    const count = ring.length - 1;
    let previousIndex = ring.head;
    for (let offset = 1; offset < ring.length; offset += 1) {
      const currentIndex = (ring.head + offset) % MAX_TRAIL_SAMPLES;
      if (ring.breakBefore[currentIndex] === 0) {
        const createdAt = ring.timestamps[currentIndex];
        assert(createdAt !== undefined, "Trail sample timestamp out of bounds");
        const intensity = computeFade(now, createdAt, fadeMs) * (offset / count);
        const bandIndex = Math.min(TRAIL_BAND_COUNT - 1, Math.floor(intensity * TRAIL_BAND_COUNT));
        const style = resolveOverlayStyle(readTelemetryWord(ring.packed, currentIndex), colorMode);
        const band = this.#acquireTrailBand(style, bandIndex);
        band.push(
          (readTelemetryWord(ring.x, previousIndex) + 0.5) * viewport.scaleX,
          (readTelemetryWord(ring.y, previousIndex) + 0.5) * viewport.scaleY,
          (readTelemetryWord(ring.x, currentIndex) + 0.5) * viewport.scaleX,
          (readTelemetryWord(ring.y, currentIndex) + 0.5) * viewport.scaleY,
        );
      }
      previousIndex = currentIndex;
    }
  }

  #acquireTrailBand(style: string, bandIndex: number): number[] {
    let entry = this.#trailStyleBands.get(style);
    if (!entry) {
      entry = { bands: Array.from({ length: TRAIL_BAND_COUNT }, () => []), active: false };
      this.#trailStyleBands.set(style, entry);
    }
    if (!entry.active) {
      entry.active = true;
      this.#activeTrailStyles.push(style);
    }
    const band = entry.bands[bandIndex];
    assert(band !== undefined, "Trail band index out of bounds");
    return band;
  }

  #flushTrailBands(bands: readonly number[][], style: string, lineWidth: number): void {
    const highContrast = this.#indicators.highContrast;
    const brightAlpha = highContrast ? HIGH_CONTRAST_BRIGHT_ALPHA : TRAIL_MAX_ALPHA;
    const backdropWidth = lineWidth * HIGH_CONTRAST_BACKDROP_WIDTH_MULTIPLIER;
    for (let bandIndex = 0; bandIndex < TRAIL_BAND_COUNT; bandIndex += 1) {
      const coords = bands[bandIndex];
      assert(coords !== undefined, "Trail band missing");
      if (coords.length === 0) {
        continue;
      }
      const ratio = (bandIndex + 1) / TRAIL_BAND_COUNT;
      this.#context.beginPath();
      for (let i = 0; i < coords.length; i += 4) {
        this.#context.moveTo(readCoord(coords, i), readCoord(coords, i + 1));
        this.#context.lineTo(readCoord(coords, i + 2), readCoord(coords, i + 3));
      }
      coords.length = 0;
      if (highContrast) {
        this.#context.strokeStyle = HIGH_CONTRAST_STYLE;
        this.#context.lineWidth = backdropWidth;
        this.#context.globalAlpha = HIGH_CONTRAST_BACKDROP_ALPHA * ratio;
        this.#context.stroke();
      }
      this.#context.strokeStyle = style;
      this.#context.lineWidth = lineWidth;
      this.#context.globalAlpha = brightAlpha * ratio;
      this.#context.stroke();
    }
  }

  #drawCursors(viewport: DrawViewport): void {
    const radius = CURSOR_RADIUS_PX * viewport.pixelRatio;
    const ringWidth = viewport.hairlineWidth;
    const highContrast = this.#indicators.highContrast;
    const workers = this.#state.workers;
    this.#bucketActiveWorkers(workers, true);
    for (const style of this.#activeStyles) {
      this.#context.beginPath();
      for (const base of this.#requireBucket(style)) {
        const centerX =
          (readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.cursorX) + 0.5) * viewport.scaleX;
        const centerY =
          (readTelemetryWord(workers, base + ACTIVE_WORKER_OFFSET.cursorY) + 0.5) * viewport.scaleY;
        this.#context.moveTo(centerX + radius, centerY);
        this.#context.arc(centerX, centerY, radius, 0, FULL_CIRCLE_RADIANS);
      }
      if (highContrast) {
        this.#context.strokeStyle = HIGH_CONTRAST_STYLE;
        this.#context.lineWidth = ringWidth * HIGH_CONTRAST_BACKDROP_WIDTH_MULTIPLIER;
        this.#context.globalAlpha = HIGH_CONTRAST_BACKDROP_ALPHA;
        this.#context.stroke();
      }
      this.#context.strokeStyle = style;
      this.#context.lineWidth = ringWidth;
      this.#context.globalAlpha = highContrast ? HIGH_CONTRAST_BRIGHT_ALPHA : CURSOR_RING_ALPHA;
      this.#context.stroke();
    }
  }

  #bucketOverlayRects(coords: Uint32Array): void {
    this.#resetStyleBuckets();
    const colorMode = this.#indicators.colorMode;
    for (let i = 0; i < coords.length; i += OVERLAY_RECT_WORDS) {
      const style = resolveOverlayStyle(
        readTelemetryWord(coords, i + OVERLAY_RECT_OFFSET.packed),
        colorMode,
      );
      this.#pushStyleOffset(style, i);
    }
  }

  #bucketActiveWorkers(workers: Uint32Array, requireCursor: boolean): void {
    this.#resetStyleBuckets();
    const colorMode = this.#indicators.colorMode;
    for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
      if (
        requireCursor
        && readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.cursorX) === NO_CURSOR_COORD
        && readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.cursorY) === NO_CURSOR_COORD
      ) {
        continue;
      }
      const style = resolveOverlayStyle(
        readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.packed),
        colorMode,
      );
      this.#pushStyleOffset(style, i);
    }
  }

  #resetStyleBuckets(): void {
    for (const style of this.#activeStyles) {
      const bucket = this.#styleBuckets.get(style);
      assert(bucket !== undefined, "Active style bucket missing");
      bucket.length = 0;
    }
    this.#activeStyles.length = 0;
  }

  #pushStyleOffset(style: string, offset: number): void {
    let bucket = this.#styleBuckets.get(style);
    if (!bucket) {
      bucket = [];
      this.#styleBuckets.set(style, bucket);
    }
    if (bucket.length === 0) {
      this.#activeStyles.push(style);
    }
    bucket.push(offset);
  }

  #requireBucket(style: string): readonly number[] {
    const bucket = this.#styleBuckets.get(style);
    assert(bucket !== undefined, "Active style bucket missing");
    return bucket;
  }

  #traceIndexedFillRects(
    coords: Uint32Array,
    offsets: readonly number[],
    viewport: DrawViewport,
  ): void {
    this.#context.beginPath();
    for (const base of offsets) {
      const rx = readTelemetryWord(coords, base + OVERLAY_RECT_OFFSET.x);
      const ry = readTelemetryWord(coords, base + OVERLAY_RECT_OFFSET.y);
      const rw = readTelemetryWord(coords, base + OVERLAY_RECT_OFFSET.width);
      const rh = readTelemetryWord(coords, base + OVERLAY_RECT_OFFSET.height);
      const left = Math.round(rx * viewport.scaleX);
      const top = Math.round(ry * viewport.scaleY);
      const right = Math.round((rx + rw) * viewport.scaleX);
      const bottom = Math.round((ry + rh) * viewport.scaleY);
      this.#context.rect(left, top, right - left, bottom - top);
    }
  }

  #drawHairlineBorders(source: RectBorderSource, viewport: DrawViewport, paint: BorderPaint): void {
    const highContrast = this.#indicators.highContrast;
    const borderAlpha = (highContrast ? HIGH_CONTRAST_BRIGHT_ALPHA : paint.alpha) * paint.fade;
    if (this.#traceHairlineBorders(source, viewport)) {
      this.#context.strokeStyle = paint.style;
      this.#context.lineWidth = viewport.hairlineWidth;
      this.#context.globalAlpha = borderAlpha;
      this.#context.stroke();
    }
    if (this.#traceFlatRects(this.#thinRects)) {
      this.#context.fillStyle = paint.style;
      this.#context.globalAlpha = borderAlpha;
      this.#context.fill();
    }
    if (this.#traceFlatRects(this.#innerBorderRects)) {
      this.#context.strokeStyle = HIGH_CONTRAST_STYLE;
      this.#context.lineWidth = viewport.hairlineWidth;
      this.#context.globalAlpha = HIGH_CONTRAST_BACKDROP_ALPHA * paint.fade;
      this.#context.stroke();
    }
  }

  #traceHairlineBorders(source: RectBorderSource, viewport: DrawViewport): boolean {
    const strokeWidth = viewport.hairlineWidth;
    const minStrokedSpan = strokeWidth * 2;
    const minInnerSpan = strokeWidth * 4;
    const half = strokeWidth * 0.5;
    const innerOffset = strokeWidth * 1.5;
    const innerReduction = strokeWidth * 3;
    const recordInnerBorder = this.#indicators.highContrast;
    let hasStroked = false;
    this.#thinRects.length = 0;
    this.#innerBorderRects.length = 0;

    this.#context.beginPath();
    for (const base of source.offsets) {
      const rectBase = base + source.fieldOffset;
      const rx = readTelemetryWord(source.words, rectBase);
      const ry = readTelemetryWord(source.words, rectBase + 1);
      const rw = readTelemetryWord(source.words, rectBase + 2);
      const rh = readTelemetryWord(source.words, rectBase + 3);
      const left = Math.round(rx * viewport.scaleX);
      const top = Math.round(ry * viewport.scaleY);
      const width = Math.round((rx + rw) * viewport.scaleX) - left;
      const height = Math.round((ry + rh) * viewport.scaleY) - top;
      const minSpan = Math.min(width, height);
      if (minSpan <= 0) {
        continue;
      }
      if (minSpan < minStrokedSpan) {
        this.#thinRects.push(left, top, width, height);
        continue;
      }
      this.#context.rect(left + half, top + half, width - strokeWidth, height - strokeWidth);
      hasStroked = true;
      if (recordInnerBorder && minSpan >= minInnerSpan) {
        this.#innerBorderRects.push(
          left + innerOffset,
          top + innerOffset,
          width - innerReduction,
          height - innerReduction,
        );
      }
    }
    return hasStroked;
  }

  #traceFlatRects(rects: number[]): boolean {
    if (rects.length === 0) {
      return false;
    }
    this.#context.beginPath();
    for (let i = 0; i < rects.length; i += 4) {
      this.#context.rect(
        readCoord(rects, i),
        readCoord(rects, i + 1),
        readCoord(rects, i + 2),
        readCoord(rects, i + 3),
      );
    }
    rects.length = 0;
    return true;
  }
}

function hasVisibleLayer(layers: LayerVisibility): boolean {
  return (
    layers.completions || layers.activeRegions || layers.splits || layers.trails || layers.cursors
  );
}

function readCoord(coords: readonly number[], index: number): number {
  const value = coords[index];
  assert(value !== undefined, "Overlay coordinates truncated");
  return value;
}
