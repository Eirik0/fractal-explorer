import { createDefaultIndicatorSettings } from "../core_protocol/app_state.ts";
import { assert } from "../core_protocol/assert.ts";
import {
  type IndicatorSettings,
  MAX_OVERLAY_FADE_MS,
  MIN_OVERLAY_FADE_MS,
  OVERLAY_COLOR_MONOCHROME,
} from "../core_protocol/transport_api.ts";
import { ACTIVE_WORKER_WORDS, NO_CURSOR_COORD, OVERLAY_RECT_WORDS } from "./frame_api.ts";
import { type FrameTelemetry } from "./frame_decoder.ts";
import {
  MONOCHROME_OVERLAY_STYLE,
  formatWorkerBadge,
  resolveOverlayStyle,
  unpackPassIndex,
  unpackWorkerId,
} from "./overlay_palette.ts";
import {
  MAX_TRAIL_SAMPLES,
  OverlayState,
  type WorkerTrailRing,
  computeFade,
  readTelemetryWord,
} from "./overlay_state.ts";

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
const BADGE_BG_STYLE = "rgb(0 0 0 / 70%)";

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

export class OverlayRenderer {
  readonly #canvas: OffscreenCanvas;
  readonly #context: OffscreenCanvasRenderingContext2D;
  readonly #state = new OverlayState();
  readonly #styleBuckets = new Map<string, number[]>();
  readonly #activeStyles: string[] = [];
  readonly #trailBands: readonly number[][] = Array.from({ length: TRAIL_BAND_COUNT }, () => []);

  #pixelRatio: number;
  #hasContent = false;
  #indicators: IndicatorSettings = createDefaultIndicatorSettings();

  constructor(canvas: OffscreenCanvas, pixelRatio: number) {
    const context = canvas.getContext("2d");
    assert(context, "Failed to get 2D overlay rendering context");
    this.#canvas = canvas;
    this.#context = context;
    this.#pixelRatio = pixelRatio;
  }

  public setIndicators(indicators: IndicatorSettings): void {
    assert(
      Number.isFinite(indicators.fadeDurationMs)
        && indicators.fadeDurationMs >= MIN_OVERLAY_FADE_MS
        && indicators.fadeDurationMs <= MAX_OVERLAY_FADE_MS,
      "Overlay fadeDurationMs out of bounds",
    );
    this.#indicators = {
      renderIndicator: indicators.renderIndicator,
      cursorTrails: indicators.cursorTrails,
      activeRegions: indicators.activeRegions,
      splitIndicator: indicators.splitIndicator,
      completionIndicator: indicators.completionIndicator,
      colorMode: indicators.colorMode,
      fadeDurationMs: indicators.fadeDurationMs,
    };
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
      trails: this.#indicators.cursorTrails && this.#state.trails.size > 0,
      cursors: this.#indicators.renderIndicator && this.#state.hasAnyCursor,
    };
  }

  #draw(now: number, vp: DrawViewport, layers: LayerVisibility): void {
    this.#context.clearRect(0, 0, this.#canvas.width, this.#canvas.height);
    if (layers.completions) {
      this.#drawCompletions(now, vp);
    }
    if (layers.activeRegions) {
      this.#drawActiveRegions(vp);
    }
    if (layers.splits) {
      this.#drawSplits(now, vp);
    }
    if (layers.trails) {
      this.#drawTrails(now, vp);
    }
    if (layers.cursors) {
      this.#drawCursors(vp);
    }
    this.#context.globalAlpha = 1;
  }

  #drawCompletions(now: number, vp: DrawViewport): void {
    const fadeMs = this.#indicators.fadeDurationMs;
    const haloWidth = COMPLETION_HALO_WIDTH_PX * vp.pixelRatio;
    const borderWidth = COMPLETION_BORDER_WIDTH_PX * vp.pixelRatio;
    const isMono = this.#indicators.colorMode === OVERLAY_COLOR_MONOCHROME;

    for (const batch of this.#state.completionBatches) {
      const fade = computeFade(now, batch.createdAt, fadeMs);
      const haloAlpha = COMPLETION_HALO_MAX_ALPHA * fade;
      const borderAlpha = COMPLETION_BORDER_MAX_ALPHA * fade;
      if (isMono) {
        this.#traceAllFillRects(batch.coords, vp);
        this.#fillCompletion(MONOCHROME_OVERLAY_STYLE, fade);
        this.#traceAllInsetOverlayRects(batch.coords, vp, haloWidth);
        this.#strokeHaloAndCore(
          MONOCHROME_OVERLAY_STYLE,
          haloWidth,
          borderWidth,
          haloAlpha,
          borderAlpha,
        );
        continue;
      }
      this.#bucketOverlayRects(batch.coords);
      for (const style of this.#activeStyles) {
        const offsets = this.#requireBucket(style);
        this.#traceIndexedFillRects(batch.coords, offsets, vp);
        this.#fillCompletion(style, fade);
        this.#traceIndexedInsetOverlayRects(batch.coords, offsets, vp, haloWidth);
        this.#strokeHaloAndCore(style, haloWidth, borderWidth, haloAlpha, borderAlpha);
      }
    }
  }

  #fillCompletion(style: string, fade: number): void {
    this.#context.fillStyle = style;
    this.#context.globalAlpha = COMPLETION_FILL_MAX_ALPHA * fade;
    this.#context.fill();
  }

  #drawActiveRegions(vp: DrawViewport): void {
    const haloWidth = ACTIVE_HALO_WIDTH_PX * vp.pixelRatio;
    const coreWidth = ACTIVE_CORE_WIDTH_PX * vp.pixelRatio;
    const workers = this.#state.workers;
    if (this.#indicators.colorMode === OVERLAY_COLOR_MONOCHROME) {
      this.#context.beginPath();
      for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
        this.#traceActiveWorkerRect(workers, i, vp, haloWidth);
      }
      this.#strokeHaloAndCore(
        MONOCHROME_OVERLAY_STYLE,
        haloWidth,
        coreWidth,
        ACTIVE_HALO_ALPHA,
        ACTIVE_CORE_ALPHA,
      );
    } else {
      this.#bucketActiveWorkers(workers, false);
      for (const style of this.#activeStyles) {
        const offsets = this.#requireBucket(style);
        this.#context.beginPath();
        for (const base of offsets) {
          this.#traceActiveWorkerRect(workers, base, vp, haloWidth);
        }
        this.#strokeHaloAndCore(style, haloWidth, coreWidth, ACTIVE_HALO_ALPHA, ACTIVE_CORE_ALPHA);
      }
    }
    this.#drawActiveRegionBadges(workers, vp);
  }

  #drawActiveRegionBadges(workers: Uint32Array, vp: DrawViewport): void {
    const minH = BADGE_MIN_HEIGHT_PX * vp.pixelRatio;
    const fontSize = Math.round(BADGE_FONT_SIZE_PX * vp.pixelRatio);
    const padX = BADGE_PAD_X_PX * vp.pixelRatio;
    const padY = BADGE_PAD_Y_PX * vp.pixelRatio;
    const margin = BADGE_MARGIN_PX * vp.pixelRatio;
    const pillH = fontSize + padY * 2;
    this.#context.font = `600 ${fontSize.toString()}px ui-monospace, monospace`;
    this.#context.textBaseline = "top";
    this.#context.globalAlpha = 1;

    for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
      const rw = readTelemetryWord(workers, i + 6) * vp.scaleX;
      const rh = readTelemetryWord(workers, i + 7) * vp.scaleY;
      if (rh < minH) {
        continue;
      }
      const packed = readTelemetryWord(workers, i);
      const label = formatWorkerBadge(unpackWorkerId(packed), unpackPassIndex(packed));
      const textMaxW = Math.ceil(label.length * fontSize * BADGE_CHAR_WIDTH_RATIO);
      const pillW = textMaxW + padX * 2;
      if (pillW + margin * 2 > rw) {
        continue;
      }
      const rx = readTelemetryWord(workers, i + 4) * vp.scaleX + margin;
      const ry = readTelemetryWord(workers, i + 5) * vp.scaleY + margin;
      this.#context.beginPath();
      this.#context.rect(rx, ry, pillW, pillH);
      this.#context.fillStyle = BADGE_BG_STYLE;
      this.#context.fill();
      this.#context.fillStyle = resolveOverlayStyle(packed, this.#indicators.colorMode);
      this.#context.fillText(label, rx + padX, ry + padY, textMaxW);
    }
  }

  #drawSplits(now: number, vp: DrawViewport): void {
    const fadeMs = this.#indicators.fadeDurationMs;
    const haloWidth = SPLIT_HALO_WIDTH_PX * vp.pixelRatio;
    const coreWidth = SPLIT_CORE_WIDTH_PX * vp.pixelRatio;
    const isMono = this.#indicators.colorMode === OVERLAY_COLOR_MONOCHROME;

    for (const batch of this.#state.splitBatches) {
      const fade = computeFade(now, batch.createdAt, fadeMs);
      const haloAlpha = SPLIT_HALO_MAX_ALPHA * fade;
      const coreAlpha = SPLIT_CORE_MAX_ALPHA * fade;
      if (isMono) {
        this.#traceAllInsetOverlayRects(batch.coords, vp, haloWidth);
        this.#strokeHaloAndCore(
          MONOCHROME_OVERLAY_STYLE,
          haloWidth,
          coreWidth,
          haloAlpha,
          coreAlpha,
        );
        continue;
      }
      this.#bucketOverlayRects(batch.coords);
      for (const style of this.#activeStyles) {
        this.#traceIndexedInsetOverlayRects(
          batch.coords,
          this.#requireBucket(style),
          vp,
          haloWidth,
        );
        this.#strokeHaloAndCore(style, haloWidth, coreWidth, haloAlpha, coreAlpha);
      }
    }
  }

  #drawTrails(now: number, vp: DrawViewport): void {
    const fadeMs = this.#indicators.fadeDurationMs;
    this.#context.lineCap = "round";
    if (this.#indicators.colorMode === OVERLAY_COLOR_MONOCHROME) {
      this.#clearTrailBands();
      for (const ring of this.#state.trails.values()) {
        this.#collectRingTrailSegments(ring, now, fadeMs, vp);
      }
      this.#flushTrailBands(MONOCHROME_OVERLAY_STYLE, vp.pixelRatio);
      return;
    }
    this.#resetStyleBuckets();
    for (const [workerId, ring] of this.#state.trails) {
      if (ring.length >= 2) {
        const style = resolveOverlayStyle(ring.packed, this.#indicators.colorMode);
        this.#pushStyleOffset(style, workerId);
      }
    }
    for (const style of this.#activeStyles) {
      this.#clearTrailBands();
      for (const workerId of this.#requireBucket(style)) {
        const ring = this.#state.trails.get(workerId);
        if (ring) {
          this.#collectRingTrailSegments(ring, now, fadeMs, vp);
        }
      }
      this.#flushTrailBands(style, vp.pixelRatio);
    }
  }

  #collectRingTrailSegments(
    ring: WorkerTrailRing,
    now: number,
    fadeMs: number,
    vp: DrawViewport,
  ): void {
    if (ring.length < 2) {
      return;
    }
    const count = ring.length - 1;
    let prevIdx = ring.head;
    for (let offset = 1; offset < ring.length; offset += 1) {
      const currIdx = (ring.head + offset) % MAX_TRAIL_SAMPLES;
      if (ring.breakBefore[currIdx] === 0) {
        const createdAt = ring.timestamps[currIdx] ?? now;
        const intensity = computeFade(now, createdAt, fadeMs) * (offset / count);
        const bandIndex = Math.min(TRAIL_BAND_COUNT - 1, Math.floor(intensity * TRAIL_BAND_COUNT));
        const band = this.#trailBands[bandIndex];
        assert(band !== undefined, "Trail band index out of bounds");
        band.push(
          (readTelemetryWord(ring.x, prevIdx) + 0.5) * vp.scaleX,
          (readTelemetryWord(ring.y, prevIdx) + 0.5) * vp.scaleY,
          (readTelemetryWord(ring.x, currIdx) + 0.5) * vp.scaleX,
          (readTelemetryWord(ring.y, currIdx) + 0.5) * vp.scaleY,
        );
      }
      prevIdx = currIdx;
    }
  }

  #flushTrailBands(style: string, pixelRatio: number): void {
    for (let bandIndex = 0; bandIndex < TRAIL_BAND_COUNT; bandIndex += 1) {
      const coords = this.#trailBands[bandIndex];
      if (!coords || coords.length === 0) {
        continue;
      }
      const ratio = (bandIndex + 1) / TRAIL_BAND_COUNT;
      const coreWidth =
        (TRAIL_MIN_WIDTH_PX + (TRAIL_MAX_WIDTH_PX - TRAIL_MIN_WIDTH_PX) * ratio) * pixelRatio;
      this.#context.beginPath();
      for (let i = 0; i < coords.length; i += 4) {
        this.#context.moveTo(coords[i] ?? 0, coords[i + 1] ?? 0);
        this.#context.lineTo(coords[i + 2] ?? 0, coords[i + 3] ?? 0);
      }
      this.#strokeHaloAndCore(
        style,
        coreWidth + TRAIL_HALO_EXTRA_PX * pixelRatio,
        coreWidth,
        TRAIL_HALO_MAX_ALPHA * ratio,
        TRAIL_CORE_MAX_ALPHA * ratio,
      );
    }
  }

  #drawCursors(vp: DrawViewport): void {
    const radius = CURSOR_RADIUS_PX * vp.pixelRatio;
    const haloWidth = CURSOR_HALO_WIDTH_PX * vp.pixelRatio;
    const ringWidth = CURSOR_RING_WIDTH_PX * vp.pixelRatio;
    const workers = this.#state.workers;
    if (this.#indicators.colorMode === OVERLAY_COLOR_MONOCHROME) {
      this.#context.beginPath();
      for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
        this.#traceCursorArcIfPresent(workers, i, vp, radius);
      }
      this.#strokeHaloAndCore(
        MONOCHROME_OVERLAY_STYLE,
        haloWidth,
        ringWidth,
        CURSOR_HALO_ALPHA,
        CURSOR_RING_ALPHA,
      );
      return;
    }
    this.#bucketActiveWorkers(workers, true);
    for (const style of this.#activeStyles) {
      this.#context.beginPath();
      for (const base of this.#requireBucket(style)) {
        this.#traceCursorArc(workers, base, vp, radius);
      }
      this.#strokeHaloAndCore(style, haloWidth, ringWidth, CURSOR_HALO_ALPHA, CURSOR_RING_ALPHA);
    }
  }

  #traceCursorArcIfPresent(
    workers: Uint32Array,
    base: number,
    vp: DrawViewport,
    radius: number,
  ): void {
    if (
      readTelemetryWord(workers, base + 2) === NO_CURSOR_COORD
      && readTelemetryWord(workers, base + 3) === NO_CURSOR_COORD
    ) {
      return;
    }
    this.#traceCursorArc(workers, base, vp, radius);
  }

  #traceCursorArc(workers: Uint32Array, base: number, vp: DrawViewport, radius: number): void {
    const centerX = (readTelemetryWord(workers, base + 2) + 0.5) * vp.scaleX;
    const centerY = (readTelemetryWord(workers, base + 3) + 0.5) * vp.scaleY;
    this.#context.moveTo(centerX + radius, centerY);
    this.#context.arc(centerX, centerY, radius, 0, FULL_CIRCLE_RADIANS);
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
      const style = resolveOverlayStyle(readTelemetryWord(coords, i), colorMode);
      this.#pushStyleOffset(style, i);
    }
  }

  #bucketActiveWorkers(workers: Uint32Array, requireCursor: boolean): void {
    this.#resetStyleBuckets();
    const colorMode = this.#indicators.colorMode;
    for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
      if (
        requireCursor
        && readTelemetryWord(workers, i + 2) === NO_CURSOR_COORD
        && readTelemetryWord(workers, i + 3) === NO_CURSOR_COORD
      ) {
        continue;
      }
      const style = resolveOverlayStyle(readTelemetryWord(workers, i), colorMode);
      this.#pushStyleOffset(style, i);
    }
  }

  #resetStyleBuckets(): void {
    for (const style of this.#activeStyles) {
      const bucket = this.#styleBuckets.get(style);
      if (bucket) {
        bucket.length = 0;
      }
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

  #clearTrailBands(): void {
    for (const band of this.#trailBands) {
      band.length = 0;
    }
  }

  #traceAllFillRects(coords: Uint32Array, vp: DrawViewport): void {
    this.#context.beginPath();
    for (let i = 0; i < coords.length; i += OVERLAY_RECT_WORDS) {
      this.#traceFillRect(coords, i, vp);
    }
  }

  #traceIndexedFillRects(coords: Uint32Array, offsets: readonly number[], vp: DrawViewport): void {
    this.#context.beginPath();
    for (const base of offsets) {
      this.#traceFillRect(coords, base, vp);
    }
  }

  #traceFillRect(coords: Uint32Array, base: number, vp: DrawViewport): void {
    const x = readTelemetryWord(coords, base + 1);
    const y = readTelemetryWord(coords, base + 2);
    const width = readTelemetryWord(coords, base + 3);
    const height = readTelemetryWord(coords, base + 4);
    this.#context.rect(x * vp.scaleX, y * vp.scaleY, width * vp.scaleX, height * vp.scaleY);
  }

  #traceAllInsetOverlayRects(coords: Uint32Array, vp: DrawViewport, haloWidth: number): void {
    this.#context.beginPath();
    for (let i = 0; i < coords.length; i += OVERLAY_RECT_WORDS) {
      this.#traceInsetRect(
        readTelemetryWord(coords, i + 1) * vp.scaleX,
        readTelemetryWord(coords, i + 2) * vp.scaleY,
        readTelemetryWord(coords, i + 3) * vp.scaleX,
        readTelemetryWord(coords, i + 4) * vp.scaleY,
        haloWidth,
      );
    }
  }

  #traceIndexedInsetOverlayRects(
    coords: Uint32Array,
    offsets: readonly number[],
    vp: DrawViewport,
    haloWidth: number,
  ): void {
    this.#context.beginPath();
    for (const base of offsets) {
      this.#traceInsetRect(
        readTelemetryWord(coords, base + 1) * vp.scaleX,
        readTelemetryWord(coords, base + 2) * vp.scaleY,
        readTelemetryWord(coords, base + 3) * vp.scaleX,
        readTelemetryWord(coords, base + 4) * vp.scaleY,
        haloWidth,
      );
    }
  }

  #traceActiveWorkerRect(
    workers: Uint32Array,
    base: number,
    vp: DrawViewport,
    haloWidth: number,
  ): void {
    this.#traceInsetRect(
      readTelemetryWord(workers, base + 4) * vp.scaleX,
      readTelemetryWord(workers, base + 5) * vp.scaleY,
      readTelemetryWord(workers, base + 6) * vp.scaleX,
      readTelemetryWord(workers, base + 7) * vp.scaleY,
      haloWidth,
    );
  }

  #traceInsetRect(x: number, y: number, width: number, height: number, haloWidth: number): void {
    const insetX = width > haloWidth ? haloWidth * 0.5 : 0;
    const insetY = height > haloWidth ? haloWidth * 0.5 : 0;
    this.#context.rect(x + insetX, y + insetY, width - insetX * 2, height - insetY * 2);
  }
}

function hasVisibleLayer(layers: LayerVisibility): boolean {
  return (
    layers.completions || layers.activeRegions || layers.splits || layers.trails || layers.cursors
  );
}
