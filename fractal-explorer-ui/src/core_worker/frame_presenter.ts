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
    this.#allocateImageData(options.fractalCanvas.width, options.fractalCanvas.height);
    this.#resetDirtyGrid(options.fractalCanvas.width, options.fractalCanvas.height);
  }

  public applyFrame(frame: DecodedFrame): void {
    // Always record the received frameSeq so stale-size frames discarded across a resize still
    // release their server in-flight credit on the next rAF tick.
    this.#pendingAckFrameSeq = frame.frameSeq;
    if (frame.width !== this.#fractalCanvas.width || frame.height !== this.#fractalCanvas.height) {
      return;
    }

    for (const tile of frame.tiles) {
      this.#blitTile(tile, frame.width);
      this.#markDirtyRect(tile.x, tile.y, tile.width, tile.height);
    }
    // Store only detached FrameTelemetry fields so tile.pixels views do not pin the incoming
    // WebSocket pixel ArrayBuffer across rAF (or while a tab is hidden).
    this.#pendingTelemetry.push({
      renderId: frame.renderId,
      workers: frame.workers,
      splits: frame.splits,
      completed: frame.completed,
    });
  }

  public applyStridedFrame(frame: StridedFrameUpdate): void {
    this.#pendingAckFrameSeq = frame.frameSeq;
    if (frame.width !== this.#fractalCanvas.width || frame.height !== this.#fractalCanvas.height) {
      return;
    }

    assert(frame.stridePixels >= frame.width, "Strided frame stride must be at least frame width");
    assert(
      frame.tiles.length >= frame.tileCount * TILE_HEADER_WORDS,
      "Strided frame tile metadata truncated",
    );
    for (let idx = 0; idx < frame.tileCount; idx += 1) {
      const base = idx * TILE_HEADER_WORDS;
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
    this.#pendingTelemetry.push({
      renderId: frame.renderId,
      workers: frame.workers,
      splits: frame.splits,
      completed: frame.completed,
    });
  }

  public resizeFractal(width: number, height: number): boolean {
    if (this.#fractalCanvas.width === width && this.#fractalCanvas.height === height) {
      return false;
    }
    // Drop old ImageData and OffscreenCanvas backing references before allocating replacements
    // so 256 MiB mobile Wasm hosts do not spike 2x peak memory across resizes.
    this.#imageData = undefined;
    this.#buffer = undefined;
    this.#dirtyTileGrid = new Uint8Array(0);
    this.#fractalCanvas.width = 0;
    this.#fractalCanvas.height = 0;
    this.#fractalCanvas.width = width;
    this.#fractalCanvas.height = height;
    this.#allocateImageData(width, height);
    this.#resetDirtyGrid(width, height);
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

    return this.#overlay.render(now, this.#fractalCanvas.width, this.#fractalCanvas.height);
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
      const srcStart = row * tile.width;
      const dstOffset = (tile.y + row) * canvasWidth + tile.x;
      buffer.set(tile.pixels.subarray(srcStart, srcStart + tile.width), dstOffset);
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
      const srcStart = pixelsWordOffset + tileY * stridePixels;
      buffer.set(
        pixels.subarray(srcStart, srcStart + tileHeight * canvasWidth),
        tileY * canvasWidth,
      );
      return;
    }
    for (let row = 0; row < tileHeight; row += 1) {
      const srcStart = pixelsWordOffset + (tileY + row) * stridePixels + tileX;
      const dstOffset = (tileY + row) * canvasWidth + tileX;
      buffer.set(pixels.subarray(srcStart, srcStart + tileWidth), dstOffset);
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

    const colStart = tileX >>> DIRTY_TILE_SHIFT;
    const colEnd = (endX - 1) >>> DIRTY_TILE_SHIFT;
    const rowStart = tileY >>> DIRTY_TILE_SHIFT;
    const rowEnd = (endY - 1) >>> DIRTY_TILE_SHIFT;
    for (let ty = rowStart; ty <= rowEnd; ty += 1) {
      const rowOffset = ty * this.#tilesX;
      for (let tx = colStart; tx <= colEnd; tx += 1) {
        const index = rowOffset + tx;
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
    if (this.#dirtyTileCount * 2 >= this.#dirtyTileGrid.length) {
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

  #flushHorizontalDirtyStrips(imageData: ImageData): void {
    const canvasWidth = this.#fractalCanvas.width;
    const canvasHeight = this.#fractalCanvas.height;
    for (let ty = 0; ty < this.#tilesY; ty += 1) {
      const rowOffset = ty * this.#tilesX;
      const stripY = ty << DIRTY_TILE_SHIFT;
      const stripHeight = Math.min(DIRTY_TILE_SIZE, canvasHeight - stripY);
      let tx = 0;
      while (tx < this.#tilesX) {
        if (this.#dirtyTileGrid[rowOffset + tx] === 0) {
          tx += 1;
          continue;
        }
        const runStart = tx;
        while (tx < this.#tilesX && this.#dirtyTileGrid[rowOffset + tx] !== 0) {
          this.#dirtyTileGrid[rowOffset + tx] = 0;
          tx += 1;
        }
        const stripX = runStart << DIRTY_TILE_SHIFT;
        const stripEndX = Math.min(canvasWidth, tx << DIRTY_TILE_SHIFT);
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
