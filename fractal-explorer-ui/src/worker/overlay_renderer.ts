import { assert } from "../assert.ts";
import { COMPLETED_WORDS, CURSOR_WORDS, SPLIT_WORDS } from "./frame_api.ts";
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

interface OverlayBatch {
  readonly coords_: Uint32Array;
  readonly createdAt_: number;
}

function computeFade(now: number, createdAt: number): number {
  const elapsed = Math.max(0, now - createdAt);
  const remaining = 1 - elapsed / FADE_DURATION_MS;
  return remaining * remaining;
}

function pruneExpiredBatches(batches: OverlayBatch[], now: number): void {
  let writeIndex = 0;
  for (const batch of batches) {
    if (now - batch.createdAt_ < FADE_DURATION_MS) {
      batches[writeIndex] = batch;
      writeIndex += 1;
    }
  }
  batches.length = writeIndex;
}

export class OverlayRenderer {
  private readonly canvas_: OffscreenCanvas;
  private readonly context_: OffscreenCanvasRenderingContext2D;
  private pixelRatio_: number;
  private hasContent_ = false;
  private renderIndicator_ = true;
  private splitIndicator_ = true;
  private completionIndicator_ = true;
  private lastRenderId_ = 0;
  private cursors_: Uint32Array = EMPTY_WORDS;
  private readonly splitBatches_: OverlayBatch[] = [];
  private readonly completionBatches_: OverlayBatch[] = [];

  constructor(canvas: OffscreenCanvas, pixelRatio: number) {
    const context = canvas.getContext("2d");
    assert(context, "Failed to get overlay Offscreen 2D context");
    this.canvas_ = canvas;
    this.context_ = context;
    this.pixelRatio_ = pixelRatio;
  }

  public setIndicators_(
    renderIndicator: boolean,
    splitIndicator: boolean,
    completionIndicator: boolean,
  ): void {
    this.renderIndicator_ = renderIndicator;
    this.splitIndicator_ = splitIndicator;
    this.completionIndicator_ = completionIndicator;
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
    this.completionBatches_.length = 0;
  }

  public updateTelemetry_(telemetry: FrameTelemetry, now: number): void {
    if (telemetry.renderId_ !== this.lastRenderId_) {
      this.lastRenderId_ = telemetry.renderId_;
      this.splitBatches_.length = 0;
      this.completionBatches_.length = 0;
    } else {
      pruneExpiredBatches(this.splitBatches_, now);
      pruneExpiredBatches(this.completionBatches_, now);
    }

    this.cursors_ = telemetry.cursors_;
    if (telemetry.splits_.length > 0) {
      this.splitBatches_.push({ coords_: telemetry.splits_, createdAt_: now });
    }
    if (telemetry.completed_.length > 0) {
      this.completionBatches_.push({ coords_: telemetry.completed_, createdAt_: now });
    }
  }

  public render_(now: number, fractalWidth: number, fractalHeight: number): boolean {
    pruneExpiredBatches(this.splitBatches_, now);
    pruneExpiredBatches(this.completionBatches_, now);

    const showCursors = this.renderIndicator_ && this.cursors_.length > 0;
    const showSplits = this.splitIndicator_ && this.splitBatches_.length > 0;
    const showCompletions = this.completionIndicator_ && this.completionBatches_.length > 0;

    if (showCursors || showSplits || showCompletions) {
      this.draw_(now, fractalWidth, fractalHeight);
      this.hasContent_ = true;
    } else if (this.hasContent_) {
      this.context_.clearRect(0, 0, this.canvas_.width, this.canvas_.height);
      this.hasContent_ = false;
    }

    return showSplits || showCompletions;
  }

  private draw_(now: number, fractalWidth: number, fractalHeight: number): void {
    const overlayWidth = this.canvas_.width;
    const overlayHeight = this.canvas_.height;
    const scaleX = overlayWidth / fractalWidth;
    const scaleY = overlayHeight / fractalHeight;

    this.context_.clearRect(0, 0, overlayWidth, overlayHeight);

    if (this.completionIndicator_ && this.completionBatches_.length > 0) {
      this.drawCompletions_(now, scaleX, scaleY);
      this.context_.globalAlpha = 1;
    }

    if (this.splitIndicator_ && this.splitBatches_.length > 0) {
      this.strokeSplitPass_(now, scaleX, scaleY, SPLIT_HALO_PASS);
      this.strokeSplitPass_(now, scaleX, scaleY, SPLIT_CORE_PASS);
      this.context_.globalAlpha = 1;
    }

    if (this.renderIndicator_ && this.cursors_.length > 0) {
      this.strokeCursors_(scaleX, scaleY, this.pixelRatio_);
    }
  }

  private drawCompletions_(now: number, scaleX: number, scaleY: number): void {
    for (const batch of this.completionBatches_) {
      const fade = computeFade(now, batch.createdAt_);
      this.fillCompletionBatch_(batch.coords_, scaleX, scaleY, fade);
      this.strokeCompletionBatch_(batch.coords_, scaleX, scaleY, fade);
    }
  }

  private fillCompletionBatch_(
    coords: Uint32Array,
    scaleX: number,
    scaleY: number,
    fade: number,
  ): void {
    this.context_.beginPath();
    for (let i = 0; i < coords.length; i += COMPLETED_WORDS) {
      const x = coords[i];
      const y = coords[i + 1];
      const width = coords[i + 2];
      const height = coords[i + 3];
      assert(
        x !== undefined && y !== undefined && width !== undefined && height !== undefined,
        "Completed buffer must contain 4-word rectangle coordinates",
      );
      this.context_.rect(x * scaleX, y * scaleY, width * scaleX, height * scaleY);
    }
    this.context_.fillStyle = COMPLETION_FILL_STYLE;
    this.context_.globalAlpha = COMPLETION_FILL_MAX_ALPHA * fade;
    this.context_.fill();
  }

  private strokeCompletionBatch_(
    coords: Uint32Array,
    scaleX: number,
    scaleY: number,
    fade: number,
  ): void {
    const haloWidth = COMPLETION_HALO_WIDTH_PX * this.pixelRatio_;
    this.context_.beginPath();
    for (let i = 0; i < coords.length; i += COMPLETED_WORDS) {
      const x = coords[i];
      const y = coords[i + 1];
      const width = coords[i + 2];
      const height = coords[i + 3];
      assert(
        x !== undefined && y !== undefined && width !== undefined && height !== undefined,
        "Completed buffer must contain 4-word rectangle coordinates",
      );
      const rx = x * scaleX;
      const ry = y * scaleY;
      const rw = width * scaleX;
      const rh = height * scaleY;
      const insetX = rw > haloWidth ? haloWidth * 0.5 : 0;
      const insetY = rh > haloWidth ? haloWidth * 0.5 : 0;
      this.context_.rect(rx + insetX, ry + insetY, rw - insetX * 2, rh - insetY * 2);
    }
    this.context_.strokeStyle = COMPLETION_HALO_STYLE;
    this.context_.lineWidth = haloWidth;
    this.context_.globalAlpha = COMPLETION_HALO_MAX_ALPHA * fade;
    this.context_.stroke();
    this.context_.strokeStyle = COMPLETION_BORDER_STYLE;
    this.context_.lineWidth = COMPLETION_BORDER_WIDTH_PX * this.pixelRatio_;
    this.context_.globalAlpha = COMPLETION_BORDER_MAX_ALPHA * fade;
    this.context_.stroke();
  }

  private strokeCursors_(scaleX: number, scaleY: number, pixelRatio: number): void {
    const radius = CURSOR_RADIUS_PX * pixelRatio;
    this.context_.beginPath();
    for (let i = 0; i < this.cursors_.length; i += CURSOR_WORDS) {
      const cursorX = this.cursors_[i];
      const cursorY = this.cursors_[i + 1];
      assert(
        cursorX !== undefined && cursorY !== undefined,
        "Cursor buffer must contain X/Y pairs",
      );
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

  private strokeSplitPass_(
    now: number,
    scaleX: number,
    scaleY: number,
    passStyle: SplitPassStyle,
  ): void {
    this.context_.strokeStyle = passStyle.style_;
    this.context_.lineWidth = passStyle.widthPx_ * this.pixelRatio_;
    for (const batch of this.splitBatches_) {
      this.context_.globalAlpha = passStyle.maxAlpha_ * computeFade(now, batch.createdAt_);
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
