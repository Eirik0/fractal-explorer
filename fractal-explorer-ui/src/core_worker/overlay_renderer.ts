import { assert } from "../core_protocol/assert.ts";
import { ACTIVE_WORKER_WORDS, NO_CURSOR_COORD, OVERLAY_RECT_WORDS } from "./frame_api.ts";
import { EMPTY_WORDS, type FrameTelemetry } from "./frame_decoder.ts";

const FADE_DURATION_MS = 550;
const FULL_CIRCLE_RADIANS = Math.PI * 2;

const CURSOR_RADIUS_PX = 5;
const CURSOR_HALO_WIDTH_PX = 2;
const CURSOR_RING_WIDTH_PX = 1;
const CURSOR_HALO_STYLE = "rgb(0 0 0 / 75%)";
const CURSOR_RING_STYLE = "rgb(255 255 255 / 95%)";

const COMPLETION_FILL_STYLE = "rgb(255 255 255)";
const COMPLETION_FILL_MAX_ALPHA = 0.22;
const COMPLETION_HALO_STYLE = "rgb(0 0 0)";
const COMPLETION_HALO_WIDTH_PX = 2;
const COMPLETION_HALO_MAX_ALPHA = 0.35;
const COMPLETION_BORDER_STYLE = "rgb(255 255 255)";
const COMPLETION_BORDER_WIDTH_PX = 1;
const COMPLETION_BORDER_MAX_ALPHA = 0.65;

export interface OverlayIndicators {
  readonly renderIndicator: boolean;
  readonly splitIndicator: boolean;
  readonly completionIndicator: boolean;
}

interface SplitPassStyle {
  readonly style: string;
  readonly widthPx: number;
  readonly maxAlpha: number;
}

const SPLIT_HALO_PASS: SplitPassStyle = {
  style: "rgb(0 0 0)",
  widthPx: 3,
  maxAlpha: 0.65,
};

const SPLIT_CORE_PASS: SplitPassStyle = {
  style: "rgb(255 255 255)",
  widthPx: 1.25,
  maxAlpha: 0.9,
};

interface OverlayBatch {
  readonly coords: Uint32Array;
  readonly createdAt: number;
}

export class OverlayRenderer {
  readonly #canvas: OffscreenCanvas;
  readonly #context: OffscreenCanvasRenderingContext2D;
  readonly #splitBatches: OverlayBatch[] = [];
  readonly #completionBatches: OverlayBatch[] = [];
  #pixelRatio: number;
  #hasContent = false;
  #renderIndicator = true;
  #splitIndicator = true;
  #completionIndicator = true;
  #lastRenderId = 0;
  #workers: Uint32Array = EMPTY_WORDS;

  constructor(canvas: OffscreenCanvas, pixelRatio: number) {
    const context = canvas.getContext("2d");
    assert(context, "Failed to get overlay Offscreen 2D context");
    this.#canvas = canvas;
    this.#context = context;
    this.#pixelRatio = pixelRatio;
  }

  public setIndicators(indicators: OverlayIndicators): void {
    this.#renderIndicator = indicators.renderIndicator;
    this.#splitIndicator = indicators.splitIndicator;
    this.#completionIndicator = indicators.completionIndicator;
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
    this.#workers = EMPTY_WORDS;
    this.#splitBatches.length = 0;
    this.#completionBatches.length = 0;
  }

  public updateTelemetry(telemetry: FrameTelemetry, now: number): void {
    if (telemetry.renderId !== this.#lastRenderId) {
      this.#lastRenderId = telemetry.renderId;
      this.#splitBatches.length = 0;
      this.#completionBatches.length = 0;
    } else {
      pruneExpiredBatches(this.#splitBatches, now);
      pruneExpiredBatches(this.#completionBatches, now);
    }

    this.#workers = telemetry.workers;
    if (telemetry.splits.length > 0) {
      this.#splitBatches.push({ coords: telemetry.splits, createdAt: now });
    }
    if (telemetry.completed.length > 0) {
      this.#completionBatches.push({ coords: telemetry.completed, createdAt: now });
    }
  }

  public render(now: number, fractalWidth: number, fractalHeight: number): boolean {
    pruneExpiredBatches(this.#splitBatches, now);
    pruneExpiredBatches(this.#completionBatches, now);

    const showCursors = this.#renderIndicator && hasAnyCursor(this.#workers);
    const showSplits = this.#splitIndicator && this.#splitBatches.length > 0;
    const showCompletions = this.#completionIndicator && this.#completionBatches.length > 0;

    if (showCursors || showSplits || showCompletions) {
      this.#draw(now, fractalWidth, fractalHeight);
      this.#hasContent = true;
    } else if (this.#hasContent) {
      this.#context.clearRect(0, 0, this.#canvas.width, this.#canvas.height);
      this.#hasContent = false;
    }

    return showSplits || showCompletions;
  }

  #draw(now: number, fractalWidth: number, fractalHeight: number): void {
    const overlayWidth = this.#canvas.width;
    const overlayHeight = this.#canvas.height;
    const scaleX = overlayWidth / fractalWidth;
    const scaleY = overlayHeight / fractalHeight;

    this.#context.clearRect(0, 0, overlayWidth, overlayHeight);

    if (this.#completionIndicator && this.#completionBatches.length > 0) {
      this.#drawCompletions(now, scaleX, scaleY);
      this.#context.globalAlpha = 1;
    }

    if (this.#splitIndicator && this.#splitBatches.length > 0) {
      this.#strokeSplitPass(now, scaleX, scaleY, SPLIT_HALO_PASS);
      this.#strokeSplitPass(now, scaleX, scaleY, SPLIT_CORE_PASS);
      this.#context.globalAlpha = 1;
    }

    if (this.#renderIndicator && hasAnyCursor(this.#workers)) {
      this.#strokeCursors(scaleX, scaleY, this.#pixelRatio);
    }
  }

  #drawCompletions(now: number, scaleX: number, scaleY: number): void {
    for (const batch of this.#completionBatches) {
      const fade = computeFade(now, batch.createdAt);
      this.#fillCompletionBatch(batch.coords, scaleX, scaleY, fade);
      this.#strokeCompletionBatch(batch.coords, scaleX, scaleY, fade);
    }
  }

  #fillCompletionBatch(coords: Uint32Array, scaleX: number, scaleY: number, fade: number): void {
    this.#context.beginPath();
    for (let i = 0; i < coords.length; i += OVERLAY_RECT_WORDS) {
      const x = coords[i + 1];
      const y = coords[i + 2];
      const width = coords[i + 3];
      const height = coords[i + 4];
      assert(
        x !== undefined && y !== undefined && width !== undefined && height !== undefined,
        "Completed buffer must contain 5-word attributed rectangle coordinates",
      );
      this.#context.rect(x * scaleX, y * scaleY, width * scaleX, height * scaleY);
    }
    this.#context.fillStyle = COMPLETION_FILL_STYLE;
    this.#context.globalAlpha = COMPLETION_FILL_MAX_ALPHA * fade;
    this.#context.fill();
  }

  #strokeCompletionBatch(coords: Uint32Array, scaleX: number, scaleY: number, fade: number): void {
    const haloWidth = COMPLETION_HALO_WIDTH_PX * this.#pixelRatio;
    this.#traceInsetRects(coords, scaleX, scaleY, haloWidth);
    this.#context.strokeStyle = COMPLETION_HALO_STYLE;
    this.#context.lineWidth = haloWidth;
    this.#context.globalAlpha = COMPLETION_HALO_MAX_ALPHA * fade;
    this.#context.stroke();
    this.#context.strokeStyle = COMPLETION_BORDER_STYLE;
    this.#context.lineWidth = COMPLETION_BORDER_WIDTH_PX * this.#pixelRatio;
    this.#context.globalAlpha = COMPLETION_BORDER_MAX_ALPHA * fade;
    this.#context.stroke();
  }

  #strokeSplitPass(now: number, scaleX: number, scaleY: number, passStyle: SplitPassStyle): void {
    const haloWidth = SPLIT_HALO_PASS.widthPx * this.#pixelRatio;
    this.#context.strokeStyle = passStyle.style;
    this.#context.lineWidth = passStyle.widthPx * this.#pixelRatio;
    for (const batch of this.#splitBatches) {
      this.#context.globalAlpha = passStyle.maxAlpha * computeFade(now, batch.createdAt);
      this.#traceInsetRects(batch.coords, scaleX, scaleY, haloWidth);
      this.#context.stroke();
    }
  }

  #traceInsetRects(coords: Uint32Array, scaleX: number, scaleY: number, haloWidth: number): void {
    this.#context.beginPath();
    for (let i = 0; i < coords.length; i += OVERLAY_RECT_WORDS) {
      const x = coords[i + 1];
      const y = coords[i + 2];
      const width = coords[i + 3];
      const height = coords[i + 4];
      assert(
        x !== undefined && y !== undefined && width !== undefined && height !== undefined,
        "Overlay rectangle buffer must contain 5-word attributed entries",
      );
      const rx = x * scaleX;
      const ry = y * scaleY;
      const rw = width * scaleX;
      const rh = height * scaleY;
      const insetX = rw > haloWidth ? haloWidth * 0.5 : 0;
      const insetY = rh > haloWidth ? haloWidth * 0.5 : 0;
      this.#context.rect(rx + insetX, ry + insetY, rw - insetX * 2, rh - insetY * 2);
    }
  }

  #strokeCursors(scaleX: number, scaleY: number, pixelRatio: number): void {
    const radius = CURSOR_RADIUS_PX * pixelRatio;
    this.#context.beginPath();
    for (let i = 0; i < this.#workers.length; i += ACTIVE_WORKER_WORDS) {
      const cursorX = this.#workers[i + 2];
      const cursorY = this.#workers[i + 3];
      assert(
        cursorX !== undefined && cursorY !== undefined,
        "Active worker buffer must contain 8-word entries",
      );
      if (cursorX === NO_CURSOR_COORD && cursorY === NO_CURSOR_COORD) {
        continue;
      }
      const centerX = (cursorX + 0.5) * scaleX;
      const centerY = (cursorY + 0.5) * scaleY;
      this.#context.moveTo(centerX + radius, centerY);
      this.#context.arc(centerX, centerY, radius, 0, FULL_CIRCLE_RADIANS);
    }
    this.#context.strokeStyle = CURSOR_HALO_STYLE;
    this.#context.lineWidth = CURSOR_HALO_WIDTH_PX * pixelRatio;
    this.#context.stroke();
    this.#context.strokeStyle = CURSOR_RING_STYLE;
    this.#context.lineWidth = CURSOR_RING_WIDTH_PX * pixelRatio;
    this.#context.stroke();
  }
}

function hasAnyCursor(workers: Uint32Array): boolean {
  for (let i = 0; i < workers.length; i += ACTIVE_WORKER_WORDS) {
    if (workers[i + 2] !== NO_CURSOR_COORD || workers[i + 3] !== NO_CURSOR_COORD) {
      return true;
    }
  }
  return false;
}

function pruneExpiredBatches(batches: OverlayBatch[], now: number): void {
  let writeIndex = 0;
  for (const batch of batches) {
    if (now - batch.createdAt < FADE_DURATION_MS) {
      batches[writeIndex] = batch;
      writeIndex += 1;
    }
  }
  batches.length = writeIndex;
}

function computeFade(now: number, createdAt: number): number {
  const elapsed = Math.max(0, now - createdAt);
  const remaining = 1 - elapsed / FADE_DURATION_MS;
  return remaining * remaining;
}
