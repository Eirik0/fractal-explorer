import { assert } from "../core_protocol/assert.ts";
import { type IndicatorSettings } from "../core_protocol/transport_api.ts";
import { DIRTY_TILE_SIZE, TILE_HEADER_WORDS } from "./frame_api.ts";
import { type DecodedFrame, type DecodedTile, type FrameTelemetry } from "./frame_decoder.ts";
import { OverlayRenderer } from "./overlay/renderer.ts";

const DIRTY_TILE_SHIFT = Math.log2(DIRTY_TILE_SIZE);

export interface FramePresenterOptions {
  readonly fractalCanvas: OffscreenCanvas;
  readonly overlayCanvas: OffscreenCanvas;
  readonly pixelRatio: number;
  readonly onFramePainted: (frameSeq: number) => void;
}

export interface StridedFrameUpdate extends FrameTelemetry {
  readonly frameSeq: number;
  readonly width: number;
  readonly height: number;
  readonly pixels: Uint32Array;
  readonly pixelsWordOffset: number;
  readonly stridePixels: number;
  readonly tiles: Uint32Array;
  readonly tileCount: number;
}

export class FramePresenter {
  readonly #fractalCanvas: OffscreenCanvas;
  readonly #fractalContext: OffscreenCanvasRenderingContext2D;
  readonly #overlay: OverlayRenderer;
  readonly #onFramePainted: (frameSeq: number) => void;
  readonly #pendingTelemetry: FrameTelemetry[] = [];

  #targetWidth: number;
  #targetHeight: number;
  #imageData: ImageData | undefined = undefined;
  #buffer: Uint32Array | undefined = undefined;
  #tilesX = 0;
  #tilesY = 0;
  #dirtyTileGrid: Uint8Array = new Uint8Array(0);
  #dirtyTileCount = 0;
  #dirtyMinX = 0;
  #dirtyMinY = 0;
  #dirtyMaxX = 0;
  #dirtyMaxY = 0;
  #pendingAckFrameSeq: number | undefined = undefined;

  constructor(options: FramePresenterOptions) {
    assert(
      Number.isInteger(DIRTY_TILE_SHIFT) && 1 << DIRTY_TILE_SHIFT === DIRTY_TILE_SIZE,
      "DIRTY_TILE_SIZE must be a power of two",
    );
    const fractalContext = options.fractalCanvas.getContext("2d");
    assert(fractalContext, "Failed to get fractal Offscreen 2D context");
    this.#fractalCanvas = options.fractalCanvas;
    this.#fractalContext = fractalContext;
    this.#overlay = new OverlayRenderer(options.overlayCanvas, options.pixelRatio);
    this.#onFramePainted = options.onFramePainted;
    this.#targetWidth = options.fractalCanvas.width;
    this.#targetHeight = options.fractalCanvas.height;
    this.#allocateImageData(this.#targetWidth, this.#targetHeight);
    this.#resetDirtyGrid(this.#targetWidth, this.#targetHeight);
  }

  public applyFrame(frame: DecodedFrame): boolean {
    // Always record the received frameSeq so stale-size frames discarded across a resize still
    // release their server in-flight credit on the next rAF tick.
    this.#pendingAckFrameSeq = frame.frameSeq;
    if (frame.width !== this.#targetWidth || frame.height !== this.#targetHeight) {
      return false;
    }

    if (frame.tiles.length > 0) {
      this.#ensureImageData(frame.width, frame.height);
      for (const tile of frame.tiles) {
        this.#blitTile(tile, frame.width);
        this.#markDirtyRect(tile.x, tile.y, tile.width, tile.height);
      }
    }
    // Store only detached FrameTelemetry fields so tile.pixels views do not pin the incoming
    // WebSocket pixel ArrayBuffer across rAF (or while a tab is hidden).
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
      this.#ensureImageData(frame.width, frame.height);
      this.#blitStridedTiles(frame);
    }
    this.#enqueueTelemetry(frame);
    return true;
  }

  public resizeFractal(width: number, height: number): boolean {
    if (this.#targetWidth === width && this.#targetHeight === height) {
      return false;
    }
    // Defer OffscreenCanvas reallocation until the first matching-size pixel frame arrives so the
    // previous bitmap stays visible under CSS `object-fit: cover` with zero black flash.
    this.#targetWidth = width;
    this.#targetHeight = height;
    this.#clearPendingDirtyTiles();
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
    this.#flushDirtyTiles();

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

  #ensureImageData(width: number, height: number): void {
    if (this.#imageData?.width === width && this.#imageData.height === height) {
      return;
    }
    // Drop old ImageData before allocating its replacement so 256 MiB mobile Wasm hosts do not
    // spike 2x peak memory across resizes, while keeping the previous OffscreenCanvas bitmap
    // intact until `#flushDirtyTiles()` commits the first matching-size pixels on rAF.
    this.#imageData = undefined;
    this.#buffer = undefined;
    this.#dirtyTileGrid = new Uint8Array(0);
    this.#allocateImageData(width, height);
    this.#resetDirtyGrid(width, height);
  }

  #clearPendingDirtyTiles(): void {
    if (this.#dirtyTileCount === 0) {
      return;
    }
    this.#dirtyTileGrid.fill(0);
    this.#dirtyTileCount = 0;
  }

  #allocateImageData(width: number, height: number): void {
    const imageData = this.#fractalContext.createImageData(width, height);
    this.#imageData = imageData;
    this.#buffer = new Uint32Array(imageData.data.buffer);
  }

  #resetDirtyGrid(width: number, height: number): void {
    this.#tilesX = Math.ceil(width / DIRTY_TILE_SIZE);
    this.#tilesY = Math.ceil(height / DIRTY_TILE_SIZE);
    const totalTiles = this.#tilesX * this.#tilesY;
    this.#dirtyTileGrid = new Uint8Array(totalTiles);
    this.#dirtyTileCount = 0;
  }

  #blitTile(tile: DecodedTile, canvasWidth: number): void {
    const buffer = this.#buffer;
    assert(buffer, "FramePresenter backing buffer must be allocated");
    if (tile.width === canvasWidth) {
      buffer.set(tile.pixels, tile.y * canvasWidth + tile.x);
      return;
    }
    for (let row = 0; row < tile.height; row += 1) {
      const sourceStart = row * tile.width;
      const destinationOffset = (tile.y + row) * canvasWidth + tile.x;
      buffer.set(tile.pixels.subarray(sourceStart, sourceStart + tile.width), destinationOffset);
    }
  }

  #enqueueTelemetry(frame: FrameTelemetry): void {
    this.#pendingTelemetry.push({
      renderId: frame.renderId,
      workers: frame.workers,
      splits: frame.splits,
      completed: frame.completed,
    });
  }

  #blitStridedTiles(frame: StridedFrameUpdate): void {
    for (let i = 0; i < frame.tileCount; i += 1) {
      const base = i * TILE_HEADER_WORDS;
      const tileX = frame.tiles[base] ?? 0;
      const tileY = frame.tiles[base + 1] ?? 0;
      const tileWidth = frame.tiles[base + 2] ?? 0;
      const tileHeight = frame.tiles[base + 3] ?? 0;
      assert(tileWidth > 0 && tileHeight > 0, "Strided tile dimensions must be positive");
      assert(
        tileX + tileWidth <= frame.width && tileY + tileHeight <= frame.height,
        "Strided tile exceeds frame bounds",
      );
      this.#blitStridedRect(frame, tileX, tileY, tileWidth, tileHeight);
      this.#markDirtyRect(tileX, tileY, tileWidth, tileHeight);
    }
  }

  #blitStridedRect(
    frame: StridedFrameUpdate,
    tileX: number,
    tileY: number,
    tileWidth: number,
    tileHeight: number,
  ): void {
    const buffer = this.#buffer;
    assert(buffer, "FramePresenter backing buffer must be allocated");
    const canvasWidth = frame.width;
    const { pixels, pixelsWordOffset, stridePixels } = frame;
    if (tileX === 0 && tileWidth === canvasWidth && stridePixels === canvasWidth) {
      const sourceStart = pixelsWordOffset + tileY * stridePixels;
      buffer.set(
        pixels.subarray(sourceStart, sourceStart + tileHeight * canvasWidth),
        tileY * canvasWidth,
      );
      return;
    }
    for (let row = 0; row < tileHeight; row += 1) {
      const sourceStart = pixelsWordOffset + (tileY + row) * stridePixels + tileX;
      const destinationOffset = (tileY + row) * canvasWidth + tileX;
      buffer.set(pixels.subarray(sourceStart, sourceStart + tileWidth), destinationOffset);
    }
  }

  #markDirtyRect(tileX: number, tileY: number, tileWidth: number, tileHeight: number): void {
    const endX = tileX + tileWidth;
    const endY = tileY + tileHeight;
    if (this.#dirtyTileCount === 0) {
      this.#dirtyMinX = tileX;
      this.#dirtyMinY = tileY;
      this.#dirtyMaxX = endX;
      this.#dirtyMaxY = endY;
    } else {
      this.#dirtyMinX = Math.min(this.#dirtyMinX, tileX);
      this.#dirtyMinY = Math.min(this.#dirtyMinY, tileY);
      this.#dirtyMaxX = Math.max(this.#dirtyMaxX, endX);
      this.#dirtyMaxY = Math.max(this.#dirtyMaxY, endY);
    }

    const columnStart = tileX >>> DIRTY_TILE_SHIFT;
    const columnEnd = (endX - 1) >>> DIRTY_TILE_SHIFT;
    const rowStart = tileY >>> DIRTY_TILE_SHIFT;
    const rowEnd = (endY - 1) >>> DIRTY_TILE_SHIFT;
    for (let row = rowStart; row <= rowEnd; row += 1) {
      const rowOffset = row * this.#tilesX;
      for (let column = columnStart; column <= columnEnd; column += 1) {
        const index = rowOffset + column;
        if (this.#dirtyTileGrid[index] === 0) {
          this.#dirtyTileGrid[index] = 1;
          this.#dirtyTileCount += 1;
        }
      }
    }
  }

  #flushDirtyTiles(): void {
    if (this.#dirtyTileCount === 0) {
      return;
    }
    const imageData = this.#imageData;
    assert(imageData, "FramePresenter ImageData must be allocated");
    if (this.#resizeCanvasForFlush(imageData.width, imageData.height)) {
      this.#fractalContext.putImageData(imageData, 0, 0, 0, 0, imageData.width, imageData.height);
      this.#dirtyTileGrid.fill(0);
    } else if (this.#dirtyTileCount * 2 >= this.#dirtyTileGrid.length) {
      this.#fractalContext.putImageData(
        imageData,
        0,
        0,
        this.#dirtyMinX,
        this.#dirtyMinY,
        this.#dirtyMaxX - this.#dirtyMinX,
        this.#dirtyMaxY - this.#dirtyMinY,
      );
      this.#dirtyTileGrid.fill(0);
    } else {
      this.#flushHorizontalDirtyStrips(imageData);
    }
    this.#dirtyTileCount = 0;
  }

  #resizeCanvasForFlush(width: number, height: number): boolean {
    if (this.#fractalCanvas.width === width && this.#fractalCanvas.height === height) {
      return false;
    }
    // Release the prior OffscreenCanvas backing store immediately before uploading the full
    // matching-size ImageData on rAF so an intervening resize never leaves a cleared black canvas.
    this.#fractalCanvas.width = 0;
    this.#fractalCanvas.height = 0;
    this.#fractalCanvas.width = width;
    this.#fractalCanvas.height = height;
    return true;
  }

  #flushHorizontalDirtyStrips(imageData: ImageData): void {
    const canvasWidth = imageData.width;
    const canvasHeight = imageData.height;
    for (let tileY = 0; tileY < this.#tilesY; tileY += 1) {
      const rowOffset = tileY * this.#tilesX;
      const stripY = tileY << DIRTY_TILE_SHIFT;
      const stripHeight = Math.min(DIRTY_TILE_SIZE, canvasHeight - stripY);
      let tileX = 0;
      while (tileX < this.#tilesX) {
        if (this.#dirtyTileGrid[rowOffset + tileX] === 0) {
          tileX += 1;
          continue;
        }
        const runStart = tileX;
        while (tileX < this.#tilesX && this.#dirtyTileGrid[rowOffset + tileX] !== 0) {
          this.#dirtyTileGrid[rowOffset + tileX] = 0;
          tileX += 1;
        }
        const stripX = runStart << DIRTY_TILE_SHIFT;
        const stripEndX = Math.min(canvasWidth, tileX << DIRTY_TILE_SHIFT);
        this.#fractalContext.putImageData(
          imageData,
          0,
          0,
          stripX,
          stripY,
          stripEndX - stripX,
          stripHeight,
        );
      }
    }
  }
}
