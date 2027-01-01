import { assert } from "../core_protocol/assert.ts";
import { type IndicatorSettings } from "../core_protocol/transport_api.ts";
import { DIRTY_TILE_SIZE, TILE_HEADER_WORDS } from "./frame_api.ts";
import {
  type DecodedFrame,
  type DecodedTile,
  type FrameTelemetry,
  unpackTileStep,
  unpackTileWidth,
} from "./frame_decoder.ts";
import { OverlayRenderer } from "./overlay/renderer.ts";

const STRIP_MAX_ROWS = DIRTY_TILE_SIZE;
const COARSE_SCRATCH_MAX_ROWS = DIRTY_TILE_SIZE;

export interface FramePresenterOptions {
  readonly fractalCanvas: OffscreenCanvas;
  readonly overlayCanvas: OffscreenCanvas;
  readonly pixelRatio: number;
  readonly onFramePainted: (frameSeq: number) => void;
  readonly createScratchCanvas?: (width: number, height: number) => OffscreenCanvas;
}

export interface StridedFrameUpdate extends FrameTelemetry {
  readonly frameSeq: number;
  readonly surfaceEpoch: number;
  readonly panX: number;
  readonly panY: number;
  readonly width: number;
  readonly height: number;
  readonly pixels: Uint32Array;
  readonly pixelsWordOffset: number;
  readonly stridePixels: number;
  readonly tiles: Uint32Array;
  readonly tileCount: number;
}

interface PendingTileBatch {
  readonly surfaceEpoch: number;
  readonly panX: number;
  readonly panY: number;
  readonly tiles: readonly DecodedTile[];
}

export class FramePresenter {
  readonly #fractalCanvas: OffscreenCanvas;
  readonly #fractalContext: OffscreenCanvasRenderingContext2D;
  readonly #overlay: OverlayRenderer;
  readonly #onFramePainted: (frameSeq: number) => void;
  readonly #createScratchCanvas: (width: number, height: number) => OffscreenCanvas;
  readonly #pendingBatches: PendingTileBatch[] = [];
  readonly #pendingTelemetry: FrameTelemetry[] = [];

  #targetWidth: number;
  #targetHeight: number;
  #surfaceEpoch = 0;
  #panX = 0;
  #panY = 0;
  #stripBuffer: StripBuffer | undefined = undefined;
  #coarseScratch: CoarseScratch | undefined = undefined;
  #pendingAckFrameSeq: number | undefined = undefined;

  constructor(options: FramePresenterOptions) {
    const fractalContext = options.fractalCanvas.getContext("2d");
    assert(fractalContext, "Failed to get fractal Offscreen 2D context");
    this.#fractalCanvas = options.fractalCanvas;
    this.#fractalContext = fractalContext;
    this.#overlay = new OverlayRenderer(options.overlayCanvas, options.pixelRatio);
    this.#onFramePainted = options.onFramePainted;
    this.#createScratchCanvas =
      options.createScratchCanvas ?? ((width, height) => new OffscreenCanvas(width, height));
    this.#targetWidth = options.fractalCanvas.width;
    this.#targetHeight = options.fractalCanvas.height;
  }

  public applyFrame(frame: DecodedFrame): boolean {
    // Always record the received frameSeq so stale-size frames discarded across a resize still
    // release their server in-flight credit on the next rAF tick.
    this.#pendingAckFrameSeq = frame.frameSeq;
    if (frame.width !== this.#targetWidth || frame.height !== this.#targetHeight) {
      return false;
    }

    if (frame.tiles.length > 0) {
      this.#pendingBatches.push({
        surfaceEpoch: frame.surfaceEpoch,
        panX: frame.panX,
        panY: frame.panY,
        tiles: frame.tiles,
      });
    }
    this.#enqueueTelemetry(frame);
    return true;
  }

  public applyStridedFrame(frame: StridedFrameUpdate): boolean {
    this.#pendingAckFrameSeq = frame.frameSeq;
    if (frame.width !== this.#targetWidth || frame.height !== this.#targetHeight) {
      return false;
    }

    assert(frame.stridePixels >= frame.width, "Strided frame stride must be at least frame width");
    assert(
      frame.tiles.length >= frame.tileCount * TILE_HEADER_WORDS,
      "Strided frame tile metadata truncated",
    );
    if (frame.tileCount > 0) {
      assert(
        this.#pendingBatches.length === 0,
        "Strided frames never interleave with queued WebSocket tiles",
      );
      this.#resizeCanvasForFlush(frame.width, frame.height);
      this.#applySurfaceShift(frame.surfaceEpoch, frame.panX, frame.panY);
      this.#blitStridedTilesDirect(frame);
    }
    this.#enqueueTelemetry(frame);
    return true;
  }

  public resizeFractal(width: number, height: number): boolean {
    if (this.#targetWidth === width && this.#targetHeight === height) {
      return false;
    }
    // Defer OffscreenCanvas reallocation until the first matching-size pixel frame paints on rAF
    // so the previous bitmap stays visible under CSS `object-fit: cover` with zero black flash.
    this.#targetWidth = width;
    this.#targetHeight = height;
    this.#surfaceEpoch = 0;
    this.#panX = 0;
    this.#panY = 0;
    this.#pendingBatches.length = 0;
    this.#pendingTelemetry.length = 0;
    this.#overlay.clear();
    return true;
  }

  public resizeOverlay(width: number, height: number, pixelRatio: number): boolean {
    return this.#overlay.resize(width, height, pixelRatio);
  }

  public setIndicators(indicators: IndicatorSettings): void {
    this.#overlay.setIndicators(indicators);
  }

  public clearOverlay(): void {
    this.#pendingTelemetry.length = 0;
    this.#overlay.clear();
  }

  public paint(now: number): boolean {
    this.#flushPendingTiles();

    if (this.#pendingAckFrameSeq !== undefined) {
      const ackSeq = this.#pendingAckFrameSeq;
      this.#pendingAckFrameSeq = undefined;
      this.#onFramePainted(ackSeq);
    }

    for (const telemetry of this.#pendingTelemetry) {
      this.#overlay.updateTelemetry(telemetry, now);
    }
    this.#pendingTelemetry.length = 0;

    return this.#overlay.render(now, this.#targetWidth, this.#targetHeight);
  }

  #enqueueTelemetry(frame: FrameTelemetry): void {
    this.#pendingTelemetry.push({
      renderId: frame.renderId,
      workers: frame.workers,
      splits: frame.splits,
      completed: frame.completed,
    });
  }

  #flushPendingTiles(): void {
    if (this.#pendingBatches.length === 0) {
      return;
    }
    this.#resizeCanvasForFlush(this.#targetWidth, this.#targetHeight);
    for (const batch of this.#pendingBatches) {
      this.#applySurfaceShift(batch.surfaceEpoch, batch.panX, batch.panY);
      for (const tile of batch.tiles) {
        if (tile.step === 1) {
          this.#blitNativeSource(tile, tile.pixels, 0, tile.width);
        } else {
          this.#blitCoarseSource(tile, tile.pixels, 0, Math.ceil(tile.width / tile.step), 1);
        }
      }
    }
    this.#pendingBatches.length = 0;
  }

  #applySurfaceShift(surfaceEpoch: number, panX: number, panY: number): void {
    if (this.#surfaceEpoch === surfaceEpoch && (panX !== this.#panX || panY !== this.#panY)) {
      const dx = panX - this.#panX;
      const dy = panY - this.#panY;
      this.#fractalContext.imageSmoothingEnabled = false;
      this.#fractalContext.drawImage(this.#fractalCanvas, dx, dy);
    }
    this.#surfaceEpoch = surfaceEpoch;
    this.#panX = panX;
    this.#panY = panY;
  }

  #blitStridedTilesDirect(frame: StridedFrameUpdate): void {
    for (let i = 0; i < frame.tileCount; i += 1) {
      const meta = readStridedTileMeta(frame, i);
      const baseOffset = frame.pixelsWordOffset + meta.y * frame.stridePixels + meta.x;
      if (meta.step === 1) {
        this.#blitNativeSource(meta, frame.pixels, baseOffset, frame.stridePixels);
      } else {
        this.#blitCoarseSource(
          meta,
          frame.pixels,
          baseOffset,
          frame.stridePixels * meta.step,
          meta.step,
        );
      }
    }
  }

  #resizeCanvasForFlush(width: number, height: number): void {
    if (this.#fractalCanvas.width === width && this.#fractalCanvas.height === height) {
      return;
    }
    // Release the prior OffscreenCanvas backing store immediately before uploading the matching
    // pixels on rAF so an intervening resize never leaves a cleared black canvas.
    this.#fractalCanvas.width = 0;
    this.#fractalCanvas.height = 0;
    this.#fractalCanvas.width = width;
    this.#fractalCanvas.height = height;
  }

  #blitNativeSource(
    tile: TileRectStep,
    pixels: Uint32Array,
    baseOffset: number,
    rowStride: number,
  ): void {
    const strip = this.#ensureStripBuffer(this.#targetWidth, this.#targetHeight);
    const stripWidth = strip.imageData.width;
    const stripMaxHeight = strip.imageData.height;

    for (let yOffset = 0; yOffset < tile.height; yOffset += stripMaxHeight) {
      const chunkHeight = Math.min(stripMaxHeight, tile.height - yOffset);
      if (tile.width === stripWidth && rowStride === stripWidth) {
        const sourceStart = baseOffset + yOffset * rowStride;
        strip.words.set(pixels.subarray(sourceStart, sourceStart + chunkHeight * stripWidth), 0);
      } else {
        for (let row = 0; row < chunkHeight; row += 1) {
          const sourceStart = baseOffset + (yOffset + row) * rowStride;
          strip.words.set(pixels.subarray(sourceStart, sourceStart + tile.width), row * stripWidth);
        }
      }
      this.#fractalContext.putImageData(
        strip.imageData,
        tile.x,
        tile.y + yOffset,
        0,
        0,
        tile.width,
        chunkHeight,
      );
    }
  }

  #blitCoarseSource(
    tile: TileRectStep,
    pixels: Uint32Array,
    baseOffset: number,
    rowStride: number,
    pixelStep: number,
  ): void {
    const scratch = this.#ensureCoarseScratch();
    const gridWidth = Math.ceil(tile.width / tile.step);
    const gridHeight = Math.ceil(tile.height / tile.step);
    const scratchWidth = scratch.imageData.width;
    const scratchMaxHeight = scratch.imageData.height;

    for (let gridY = 0; gridY < gridHeight; gridY += scratchMaxHeight) {
      const chunkGridHeight = Math.min(scratchMaxHeight, gridHeight - gridY);
      const chunkOffset = baseOffset + gridY * rowStride;
      if (pixelStep === 1 && rowStride === gridWidth) {
        copyPackedCoarseChunk(scratch, pixels, chunkOffset, gridWidth, chunkGridHeight);
        this.#drawCoarseChunk(scratch, tile, gridY, gridWidth, chunkGridHeight);
        continue;
      }
      for (let row = 0; row < chunkGridHeight; row += 1) {
        const rowBase = chunkOffset + row * rowStride;
        const destinationBase = row * scratchWidth;
        for (let gx = 0; gx < gridWidth; gx += 1) {
          scratch.words[destinationBase + gx] = pixels[rowBase + gx * pixelStep] ?? 0;
        }
      }
      this.#drawCoarseChunk(scratch, tile, gridY, gridWidth, chunkGridHeight);
    }
  }

  #ensureStripBuffer(width: number, height: number): StripBuffer {
    const stripHeight = Math.min(height, STRIP_MAX_ROWS);
    if (
      this.#stripBuffer?.imageData.width === width
      && this.#stripBuffer.imageData.height === stripHeight
    ) {
      return this.#stripBuffer;
    }
    this.#stripBuffer = undefined;
    const imageData = this.#fractalContext.createImageData(width, stripHeight);
    const strip: StripBuffer = { imageData, words: new Uint32Array(imageData.data.buffer) };
    this.#stripBuffer = strip;
    return strip;
  }

  #ensureCoarseScratch(): CoarseScratch {
    const scratchWidth = Math.ceil(this.#targetWidth / 2);
    const scratchHeight = Math.min(COARSE_SCRATCH_MAX_ROWS, Math.ceil(this.#targetHeight / 2));
    if (
      this.#coarseScratch?.canvas.width === scratchWidth
      && this.#coarseScratch.canvas.height === scratchHeight
    ) {
      return this.#coarseScratch;
    }
    if (this.#coarseScratch) {
      this.#coarseScratch.canvas.width = 0;
      this.#coarseScratch.canvas.height = 0;
      this.#coarseScratch = undefined;
    }
    const canvas = this.#createScratchCanvas(scratchWidth, scratchHeight);
    const context = canvas.getContext("2d");
    assert(context, "Failed to get coarse scratch Offscreen 2D context");
    const imageData = context.createImageData(scratchWidth, scratchHeight);
    const scratch: CoarseScratch = {
      canvas,
      context,
      imageData,
      words: new Uint32Array(imageData.data.buffer),
    };
    this.#coarseScratch = scratch;
    return scratch;
  }

  #drawCoarseChunk(
    scratch: CoarseScratch,
    tile: TileRectStep,
    gridY: number,
    gridWidth: number,
    chunkGridHeight: number,
  ): void {
    scratch.context.putImageData(scratch.imageData, 0, 0, 0, 0, gridWidth, chunkGridHeight);
    this.#fractalContext.imageSmoothingEnabled = false;
    const destinationX = tile.x;
    const destinationY = tile.y + gridY * tile.step;
    const destinationWidth = gridWidth * tile.step;
    const destinationHeight = chunkGridHeight * tile.step;
    assert(
      destinationX + destinationWidth <= tile.x + tile.width
        || tile.x + tile.width === this.#targetWidth,
      "Interior coarse tile width must divide cleanly by step",
    );
    assert(
      destinationY + destinationHeight <= tile.y + tile.height
        || tile.y + tile.height === this.#targetHeight,
      "Interior coarse tile height must divide cleanly by step",
    );
    this.#fractalContext.drawImage(
      scratch.canvas,
      0,
      0,
      gridWidth,
      chunkGridHeight,
      destinationX,
      destinationY,
      destinationWidth,
      destinationHeight,
    );
  }
}

interface StripBuffer {
  readonly imageData: ImageData;
  readonly words: Uint32Array;
}

interface CoarseScratch {
  readonly canvas: OffscreenCanvas;
  readonly context: OffscreenCanvasRenderingContext2D;
  readonly imageData: ImageData;
  readonly words: Uint32Array;
}

interface TileRectStep {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly step: number;
}

function copyPackedCoarseChunk(
  scratch: CoarseScratch,
  pixels: Uint32Array,
  chunkOffset: number,
  gridWidth: number,
  chunkGridHeight: number,
): void {
  const scratchWidth = scratch.imageData.width;
  if (gridWidth === scratchWidth) {
    scratch.words.set(pixels.subarray(chunkOffset, chunkOffset + chunkGridHeight * gridWidth), 0);
    return;
  }
  for (let row = 0; row < chunkGridHeight; row += 1) {
    const sourceStart = chunkOffset + row * gridWidth;
    scratch.words.set(pixels.subarray(sourceStart, sourceStart + gridWidth), row * scratchWidth);
  }
}

function readStridedTileMeta(frame: StridedFrameUpdate, index: number): TileRectStep {
  const base = index * TILE_HEADER_WORDS;
  const x = frame.tiles[base] ?? 0;
  const y = frame.tiles[base + 1] ?? 0;
  const packedWidth = frame.tiles[base + 2] ?? 0;
  const height = frame.tiles[base + 3] ?? 0;
  const width = unpackTileWidth(packedWidth);
  const step = unpackTileStep(packedWidth);
  assert(width > 0 && height > 0, "Strided tile dimensions must be positive");
  assert(
    x + width <= frame.width && y + height <= frame.height,
    "Strided tile exceeds frame bounds",
  );
  return { x, y, width, height, step };
}
