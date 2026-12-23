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
  unpackPassIndex,
  unpackWorkerId,
} from "../frame_decoder.ts";
import { formatWorkerBadge, resolveOverlayStyle } from "./palette.ts";
import {
  MAX_TRAIL_SAMPLES,
  OverlayState,
  type ReadonlyWorkerTrailRing,
  computeFade,
} from "./state.ts";

const FULL_CIRCLE_RADIANS = Math.PI * 2;
const TRAIL_BAND_COUNT = 8;

const CURSOR_RADIUS_PX = 5;
const CURSOR_HALO_WIDTH_PX = 2;
const CURSOR_RING_WIDTH_PX = 1;
const CURSOR_HALO_ALPHA = 0.75;
const CURSOR_RING_ALPHA = 0.95;
const HALO_STYLE = "rgb(0 0 0)";

const TRAIL_MIN_WIDTH_PX = 0.75;
const TRAIL_MAX_WIDTH_PX = 2.75;
const TRAIL_HALO_EXTRA_PX = 1.5;
const TRAIL_HALO_MAX_ALPHA = 0.5;
const TRAIL_CORE_MAX_ALPHA = 0.85;

const ACTIVE_HALO_WIDTH_PX = 2;
const ACTIVE_HALO_ALPHA = 0.32;
const ACTIVE_CORE_WIDTH_PX = 1;
const ACTIVE_CORE_ALPHA = 0.6;
const BADGE_MIN_HEIGHT_PX = 24;
const BADGE_FONT_SIZE_PX = 10;
const BADGE_CHAR_WIDTH_RATIO = 0.62;
const BADGE_PAD_X_PX = 4;
const BADGE_PAD_Y_PX = 2;
const BADGE_MARGIN_PX = 3;
const BADGE_BACKGROUND_STYLE = "rgb(0 0 0 / 70%)";

const COMPLETION_FILL_MAX_ALPHA = 0.22;
const COMPLETION_HALO_WIDTH_PX = 2;
const COMPLETION_HALO_MAX_ALPHA = 0.35;
const COMPLETION_BORDER_WIDTH_PX = 1;
const COMPLETION_BORDER_MAX_ALPHA = 0.65;

const SPLIT_HALO_WIDTH_PX = 3;
const SPLIT_HALO_MAX_ALPHA = 0.65;
const SPLIT_CORE_WIDTH_PX = 1.25;
const SPLIT_CORE_MAX_ALPHA = 0.9;

interface DrawViewport {
  readonly scaleX: number;
  readonly scaleY: number;
  readonly pixelRatio: number;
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
    } else if (!this.#indicators.cursorTrails) {
      this.#state.clearTrails();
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
    this.#state.update(
      telemetry,
      now,
      this.#indicators.fadeDurationMs,
      this.#indicators.cursorTrails,
    );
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
    const haloWidth = COMPLETION_HALO_WIDTH_PX * viewport.pixelRatio;
    const borderWidth = COMPLETION_BORDER_WIDTH_PX * viewport.pixelRatio;

    for (const batch of this.#state.completionBatches) {
      const fade = computeFade(now, batch.createdAt, fadeMs);
      const haloAlpha = COMPLETION_HALO_MAX_ALPHA * fade;
      const borderAlpha = COMPLETION_BORDER_MAX_ALPHA * fade;
      this.#bucketOverlayRects(batch.coords);
      for (const style of this.#activeStyles) {
        const offsets = this.#requireBucket(style);
        this.#traceIndexedFillRects(batch.coords, offsets, viewport);
        this.#context.fillStyle = style;
        this.#context.globalAlpha = COMPLETION_FILL_MAX_ALPHA * fade;
        this.#context.fill();
        this.#traceIndexedInsetRects(
          batch.coords,
          offsets,
          OVERLAY_RECT_OFFSET.x,
          viewport,
          haloWidth,
        );
        this.#strokeHaloAndCore(style, haloWidth, borderWidth, haloAlpha, borderAlpha);
      }
    }
  }

  #drawActiveRegions(viewport: DrawViewport): void {
    const haloWidth = ACTIVE_HALO_WIDTH_PX * viewport.pixelRatio;
    const coreWidth = ACTIVE_CORE_WIDTH_PX * viewport.pixelRatio;
    const workers = this.#state.workers;
    this.#bucketActiveWorkers(workers, false);
    for (const style of this.#activeStyles) {
      const offsets = this.#requireBucket(style);
      this.#traceIndexedInsetRects(
        workers,
        offsets,
        ACTIVE_WORKER_OFFSET.boundsX,
        viewport,
        haloWidth,
      );
      this.#strokeHaloAndCore(style, haloWidth, coreWidth, ACTIVE_HALO_ALPHA, ACTIVE_CORE_ALPHA);
    }
    this.#drawActiveRegionBadges(workers, viewport);
  }

  #drawActiveRegionBadges(workers: Uint32Array, viewport: DrawViewport): void {
    const minHeight = BADGE_MIN_HEIGHT_PX * viewport.pixelRatio;
    const fontSize = Math.round(BADGE_FONT_SIZE_PX * viewport.pixelRatio);
    const padX = BADGE_PAD_X_PX * viewport.pixelRatio;
    const padY = BADGE_PAD_Y_PX * viewport.pixelRatio;
    const margin = BADGE_MARGIN_PX * viewport.pixelRatio;
    const pillHeight = fontSize + padY * 2;
    this.#context.font = `600 ${fontSize.toString()}px ui-monospace, monospace`;
    this.#context.textBaseline = "top";
    this.#context.globalAlpha = 1;

    for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
      const regionWidth =
        readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.boundsWidth) * viewport.scaleX;
      const regionHeight =
        readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.boundsHeight) * viewport.scaleY;
      if (regionHeight < minHeight) {
        continue;
      }
      const packed = readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.packed);
      const label = formatWorkerBadge(unpackWorkerId(packed), unpackPassIndex(packed));
      const textMaxWidth = Math.ceil(label.length * fontSize * BADGE_CHAR_WIDTH_RATIO);
      const pillWidth = textMaxWidth + padX * 2;
      if (pillWidth + margin * 2 > regionWidth) {
        continue;
      }
      const badgeX =
        readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.boundsX) * viewport.scaleX + margin;
      const badgeY =
        readTelemetryWord(workers, i + ACTIVE_WORKER_OFFSET.boundsY) * viewport.scaleY + margin;
      this.#context.beginPath();
      this.#context.rect(badgeX, badgeY, pillWidth, pillHeight);
      this.#context.fillStyle = BADGE_BACKGROUND_STYLE;
      this.#context.fill();
      this.#context.fillStyle = resolveOverlayStyle(packed, this.#indicators.colorMode);
      this.#context.fillText(label, badgeX + padX, badgeY + padY, textMaxWidth);
    }
  }

  #drawSplits(now: number, viewport: DrawViewport): void {
    const fadeMs = this.#indicators.fadeDurationMs;
    const haloWidth = SPLIT_HALO_WIDTH_PX * viewport.pixelRatio;
    const coreWidth = SPLIT_CORE_WIDTH_PX * viewport.pixelRatio;

    for (const batch of this.#state.splitBatches) {
      const fade = computeFade(now, batch.createdAt, fadeMs);
      const haloAlpha = SPLIT_HALO_MAX_ALPHA * fade;
      const coreAlpha = SPLIT_CORE_MAX_ALPHA * fade;
      this.#bucketOverlayRects(batch.coords);
      for (const style of this.#activeStyles) {
        const offsets = this.#requireBucket(style);
        this.#traceIndexedInsetRects(
          batch.coords,
          offsets,
          OVERLAY_RECT_OFFSET.x,
          viewport,
          haloWidth,
        );
        this.#strokeHaloAndCore(style, haloWidth, coreWidth, haloAlpha, coreAlpha);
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
      this.#flushTrailBands(entry.bands, style, viewport.pixelRatio);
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

  #flushTrailBands(bands: readonly number[][], style: string, pixelRatio: number): void {
    for (let bandIndex = 0; bandIndex < TRAIL_BAND_COUNT; bandIndex += 1) {
      const coords = bands[bandIndex];
      assert(coords !== undefined, "Trail band missing");
      if (coords.length === 0) {
        continue;
      }
      const ratio = (bandIndex + 1) / TRAIL_BAND_COUNT;
      const coreWidth =
        (TRAIL_MIN_WIDTH_PX + (TRAIL_MAX_WIDTH_PX - TRAIL_MIN_WIDTH_PX) * ratio) * pixelRatio;
      this.#context.beginPath();
      for (let i = 0; i < coords.length; i += 4) {
        this.#context.moveTo(readTrailCoord(coords, i), readTrailCoord(coords, i + 1));
        this.#context.lineTo(readTrailCoord(coords, i + 2), readTrailCoord(coords, i + 3));
      }
      coords.length = 0;
      this.#strokeHaloAndCore(
        style,
        coreWidth + TRAIL_HALO_EXTRA_PX * pixelRatio,
        coreWidth,
        TRAIL_HALO_MAX_ALPHA * ratio,
        TRAIL_CORE_MAX_ALPHA * ratio,
      );
    }
  }

  #drawCursors(viewport: DrawViewport): void {
    const radius = CURSOR_RADIUS_PX * viewport.pixelRatio;
    const haloWidth = CURSOR_HALO_WIDTH_PX * viewport.pixelRatio;
    const ringWidth = CURSOR_RING_WIDTH_PX * viewport.pixelRatio;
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
      this.#strokeHaloAndCore(style, haloWidth, ringWidth, CURSOR_HALO_ALPHA, CURSOR_RING_ALPHA);
    }
  }

  #strokeHaloAndCore(
    style: string,
    haloWidth: number,
    coreWidth: number,
    haloAlpha: number,
    coreAlpha: number,
  ): void {
    this.#context.strokeStyle = HALO_STYLE;
    this.#context.lineWidth = haloWidth;
    this.#context.globalAlpha = haloAlpha;
    this.#context.stroke();

    this.#context.strokeStyle = style;
    this.#context.lineWidth = coreWidth;
    this.#context.globalAlpha = coreAlpha;
    this.#context.stroke();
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
      this.#context.rect(
        readTelemetryWord(coords, base + OVERLAY_RECT_OFFSET.x) * viewport.scaleX,
        readTelemetryWord(coords, base + OVERLAY_RECT_OFFSET.y) * viewport.scaleY,
        readTelemetryWord(coords, base + OVERLAY_RECT_OFFSET.width) * viewport.scaleX,
        readTelemetryWord(coords, base + OVERLAY_RECT_OFFSET.height) * viewport.scaleY,
      );
    }
  }

  #traceIndexedInsetRects(
    words: Uint32Array,
    offsets: readonly number[],
    rectFieldOffset: number,
    viewport: DrawViewport,
    haloWidth: number,
  ): void {
    this.#context.beginPath();
    for (const base of offsets) {
      const rectBase = base + rectFieldOffset;
      const x = readTelemetryWord(words, rectBase) * viewport.scaleX;
      const y = readTelemetryWord(words, rectBase + 1) * viewport.scaleY;
      const width = readTelemetryWord(words, rectBase + 2) * viewport.scaleX;
      const height = readTelemetryWord(words, rectBase + 3) * viewport.scaleY;
      const insetX = width > haloWidth ? haloWidth * 0.5 : 0;
      const insetY = height > haloWidth ? haloWidth * 0.5 : 0;
      this.#context.rect(x + insetX, y + insetY, width - insetX * 2, height - insetY * 2);
    }
  }
}

function hasVisibleLayer(layers: LayerVisibility): boolean {
  return (
    layers.completions || layers.activeRegions || layers.splits || layers.trails || layers.cursors
  );
}

function readTrailCoord(coords: readonly number[], index: number): number {
  const value = coords[index];
  assert(value !== undefined, "Trail segment coordinates truncated");
  return value;
}
