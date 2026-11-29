import { assert } from "../assert.ts";
import { CURSOR_WORDS, EMPTY_WORDS, SPLIT_WORDS } from "./frame.decoder.ts";

const SPLIT_FADE_DURATION_MS = 550;
const FULL_CIRCLE_RADIANS = Math.PI * 2;

const CURSOR_RADIUS_PX = 5;
const CURSOR_HALO_WIDTH_PX = 2;
const CURSOR_RING_WIDTH_PX = 1;
const CURSOR_HALO_STYLE = "rgb(0 0 0 / 75%)";
const CURSOR_RING_STYLE = "rgb(255 255 255 / 95%)";

interface SplitPassStyle {
  readonly style_: string;
  readonly widthPx_: number;
  readonly maxAlpha_: number;
}

const SPLIT_HALO_PASS: SplitPassStyle = {
  style_: "rgb(0 0 0)",
  widthPx_: 3,
  maxAlpha_: 0.65,
};

const SPLIT_CORE_PASS: SplitPassStyle = {
  style_: "rgb(255 255 255)",
  widthPx_: 1.25,
  maxAlpha_: 0.9,
};

interface SplitBatch {
  readonly coords_: Uint32Array;
  readonly createdAt_: number;
}

function computeSplitFade(now: number, createdAt: number): number {
  const elapsed = Math.max(0, now - createdAt);
  const remaining = 1 - elapsed / SPLIT_FADE_DURATION_MS;
  return remaining * remaining;
}

export class OverlayRenderer {
  private readonly canvas_: OffscreenCanvas;
  private readonly context_: OffscreenCanvasRenderingContext2D;
  private pixelRatio_: number;
  private hasContent_ = false;
  private renderIndicator_ = true;
  private splitIndicator_ = true;
  private lastRenderId_ = 0;
  private cursors_: Uint32Array = EMPTY_WORDS;
  private readonly splitBatches_: SplitBatch[] = [];

  constructor(canvas: OffscreenCanvas, pixelRatio: number) {
    const context = canvas.getContext("2d");
    assert(context, "Failed to get overlay Offscreen 2D context");
    this.canvas_ = canvas;
    this.context_ = context;
    this.pixelRatio_ = pixelRatio;
  }

  public setIndicators_(renderIndicator: boolean, splitIndicator: boolean): void {
    this.renderIndicator_ = renderIndicator;
    this.splitIndicator_ = splitIndicator;
  }

  public resize_(width: number, height: number, pixelRatio: number): boolean {
    const dimensionsChanged = this.canvas_.width !== width || this.canvas_.height !== height;
    if (!dimensionsChanged && this.pixelRatio_ === pixelRatio) return false;
    if (dimensionsChanged) {
      this.canvas_.width = width;
      this.canvas_.height = height;
      this.hasContent_ = false;
    }
    this.pixelRatio_ = pixelRatio;
    return true;
  }

  public clear_(): void {
    this.cursors_ = EMPTY_WORDS;
    this.splitBatches_.length = 0;
  }

  public updateTelemetry_(renderId: number, cursors: Uint32Array, splits: Uint32Array, now: number): void {
    if (renderId !== this.lastRenderId_) {
      this.lastRenderId_ = renderId;
      this.splitBatches_.length = 0;
    } else {
      this.pruneExpiredBatches_(now);
    }

    this.cursors_ = cursors;
    if (splits.length > 0) {
      this.splitBatches_.push({ coords_: splits, createdAt_: now });
    }
  }

  public render_(now: number, fractalWidth: number, fractalHeight: number): boolean {
    this.pruneExpiredBatches_(now);

    const showCursors = this.renderIndicator_ && this.cursors_.length > 0;
    const showSplits = this.splitIndicator_ && this.splitBatches_.length > 0;

    if (showCursors || showSplits) {
      this.draw_(now, fractalWidth, fractalHeight, showCursors, showSplits);
      this.hasContent_ = true;
    } else if (this.hasContent_) {
      this.context_.clearRect(0, 0, this.canvas_.width, this.canvas_.height);
      this.hasContent_ = false;
    }

    return showSplits;
  }

  private pruneExpiredBatches_(now: number): void {
    let writeIndex = 0;
    for (const batch of this.splitBatches_) {
      if (now - batch.createdAt_ < SPLIT_FADE_DURATION_MS) {
        this.splitBatches_[writeIndex] = batch;
        writeIndex += 1;
      }
    }
    this.splitBatches_.length = writeIndex;
  }

  private draw_(now: number, fractalWidth: number, fractalHeight: number, showCursors: boolean, showSplits: boolean): void {
    const overlayWidth = this.canvas_.width;
    const overlayHeight = this.canvas_.height;
    const scaleX = overlayWidth / fractalWidth;
    const scaleY = overlayHeight / fractalHeight;

    this.context_.clearRect(0, 0, overlayWidth, overlayHeight);

    if (showSplits) {
      this.strokeSplitPass_(now, scaleX, scaleY, SPLIT_HALO_PASS);
      this.strokeSplitPass_(now, scaleX, scaleY, SPLIT_CORE_PASS);
      this.context_.globalAlpha = 1;
    }

    if (showCursors) {
      this.strokeCursors_(scaleX, scaleY, this.pixelRatio_);
    }
  }

  private strokeCursors_(scaleX: number, scaleY: number, pixelRatio: number): void {
    const radius = CURSOR_RADIUS_PX * pixelRatio;
    this.context_.beginPath();
    for (let i = 0; i < this.cursors_.length; i += CURSOR_WORDS) {
      const cursorX = this.cursors_[i];
      const cursorY = this.cursors_[i + 1];
      assert(cursorX !== undefined && cursorY !== undefined, "Cursor buffer must contain X/Y pairs");
      const centerX = (cursorX + 0.5) * scaleX;
      const centerY = (cursorY + 0.5) * scaleY;
      this.context_.moveTo(centerX + radius, centerY);
      this.context_.arc(centerX, centerY, radius, 0, FULL_CIRCLE_RADIANS);
    }
    this.context_.strokeStyle = CURSOR_HALO_STYLE;
    this.context_.lineWidth = CURSOR_HALO_WIDTH_PX * pixelRatio;
    this.context_.stroke();
    this.context_.strokeStyle = CURSOR_RING_STYLE;
    this.context_.lineWidth = CURSOR_RING_WIDTH_PX * pixelRatio;
    this.context_.stroke();
  }

  private strokeSplitPass_(now: number, scaleX: number, scaleY: number, passStyle: SplitPassStyle): void {
    this.context_.strokeStyle = passStyle.style_;
    this.context_.lineWidth = passStyle.widthPx_ * this.pixelRatio_;
    for (const batch of this.splitBatches_) {
      this.context_.globalAlpha = passStyle.maxAlpha_ * computeSplitFade(now, batch.createdAt_);
      this.strokeSplitBatch_(batch.coords_, scaleX, scaleY);
    }
  }

  private strokeSplitBatch_(coords: Uint32Array, scaleX: number, scaleY: number): void {
    this.context_.beginPath();
    for (let i = 0; i < coords.length; i += SPLIT_WORDS) {
      const x1 = coords[i];
      const y1 = coords[i + 1];
      const x2 = coords[i + 2];
      const y2 = coords[i + 3];
      assert(
        x1 !== undefined && y1 !== undefined && x2 !== undefined && y2 !== undefined,
        "Split buffer must contain 4-word line coordinates",
      );
      this.context_.moveTo(x1 * scaleX, y1 * scaleY);
      this.context_.lineTo(x2 * scaleX, y2 * scaleY);
    }
    this.context_.stroke();
  }
}
