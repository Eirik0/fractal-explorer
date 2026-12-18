import { assert } from "../core_protocol/assert.ts";
import { DIRTY_TILE_SIZE } from "./frame_api.ts";
import { type DecodedFrame, type DecodedTile, type FrameTelemetry } from "./frame_decoder.ts";
import { type OverlayIndicators, OverlayRenderer } from "./overlay_renderer.ts";

const DIRTY_TILE_SHIFT = Math.log2(DIRTY_TILE_SIZE);

export interface FramePresenterOptions {
  readonly fractalCanvas: OffscreenCanvas;
  readonly overlayCanvas: OffscreenCanvas;
  readonly pixelRatio: number;
  readonly onFramePainted: (frameSeq: number) => void;
  readonly scheduleFrame?: ((callback: (now: number) => void) => void) | undefined;
}

export class FramePresenter {
  readonly #fractalCanvas: OffscreenCanvas;
  readonly #fractalContext: OffscreenCanvasRenderingContext2D;
  readonly #overlay: OverlayRenderer;
  readonly #onFramePainted: (frameSeq: number) => void;
  readonly #scheduleAnimationFrame: (callback: (now: number) => void) => void;
  readonly #pendingTelemetry: FrameTelemetry[] = [];

  readonly #renderFrame = (now: number): void => {
    this.#paintFrame(now);
  };

  #imageData: ImageData;
  #buffer: Uint32Array;
  #tilesX = 0;
  #tilesY = 0;
  #dirtyTileGrid: Uint8Array = new Uint8Array(0);
  #dirtyTileCount = 0;
  #frameRequested = false;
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
    this.#scheduleAnimationFrame =
      options.scheduleFrame
      ?? ((callback: (now: number) => void): void => {
        globalThis.requestAnimationFrame(callback);
      });
    this.#imageData = fractalContext.createImageData(
      options.fractalCanvas.width,
      options.fractalCanvas.height,
    );
    this.#buffer = new Uint32Array(this.#imageData.data.buffer);
    this.#resetDirtyGrid(options.fractalCanvas.width, options.fractalCanvas.height);
  }

  public applyFrame(frame: DecodedFrame): void {
    // Always record the received frameSeq so stale-size frames discarded across a resize still
    // release their server in-flight credit on the next rAF tick.
    this.#pendingAckFrameSeq = frame.frameSeq;
    if (frame.width !== this.#fractalCanvas.width || frame.height !== this.#fractalCanvas.height) {
      this.#scheduleFrame();
      return;
    }

    for (const tile of frame.tiles) {
      this.#blitTile(tile, frame.width);
      this.#markDirtyTile(tile);
    }
    // Store only detached FrameTelemetry fields so tile.pixels views do not pin the incoming
    // WebSocket pixel ArrayBuffer across rAF (or while a tab is hidden).
    this.#pendingTelemetry.push({
      renderId: frame.renderId,
      cursors: frame.cursors,
      splits: frame.splits,
      completed: frame.completed,
    });
    this.#scheduleFrame();
  }

  public resizeFractal(width: number, height: number): void {
    if (this.#fractalCanvas.width === width && this.#fractalCanvas.height === height) {
      return;
    }
    this.#fractalCanvas.width = width;
    this.#fractalCanvas.height = height;
    this.#imageData = this.#fractalContext.createImageData(width, height);
    this.#buffer = new Uint32Array(this.#imageData.data.buffer);
    this.#resetDirtyGrid(width, height);
    this.#pendingTelemetry.length = 0;
    this.#overlay.clear();
    this.#scheduleFrame();
  }

  public resizeOverlay(width: number, height: number, pixelRatio: number): void {
    if (this.#overlay.resize(width, height, pixelRatio)) {
      this.#scheduleFrame();
    }
  }

  public setIndicators(indicators: OverlayIndicators): void {
    this.#overlay.setIndicators(indicators);
    this.#scheduleFrame();
  }

  public clearOverlay(): void {
    this.#pendingTelemetry.length = 0;
    this.#overlay.clear();
    this.#scheduleFrame();
  }

  #resetDirtyGrid(width: number, height: number): void {
    this.#tilesX = Math.ceil(width / DIRTY_TILE_SIZE);
    this.#tilesY = Math.ceil(height / DIRTY_TILE_SIZE);
    const totalTiles = this.#tilesX * this.#tilesY;
    this.#dirtyTileGrid = new Uint8Array(totalTiles);
    this.#dirtyTileCount = 0;
  }

  #blitTile(tile: DecodedTile, canvasWidth: number): void {
    if (tile.width === canvasWidth) {
      this.#buffer.set(tile.pixels, tile.y * canvasWidth + tile.x);
      return;
    }
    for (let row = 0; row < tile.height; row += 1) {
      const srcStart = row * tile.width;
      const dstOffset = (tile.y + row) * canvasWidth + tile.x;
      this.#buffer.set(tile.pixels.subarray(srcStart, srcStart + tile.width), dstOffset);
    }
  }

  #markDirtyTile(tile: DecodedTile): void {
    const endX = tile.x + tile.width;
    const endY = tile.y + tile.height;
    if (this.#dirtyTileCount === 0) {
      this.#dirtyMinX = tile.x;
      this.#dirtyMinY = tile.y;
      this.#dirtyMaxX = endX;
      this.#dirtyMaxY = endY;
    } else {
      this.#dirtyMinX = Math.min(this.#dirtyMinX, tile.x);
      this.#dirtyMinY = Math.min(this.#dirtyMinY, tile.y);
      this.#dirtyMaxX = Math.max(this.#dirtyMaxX, endX);
      this.#dirtyMaxY = Math.max(this.#dirtyMaxY, endY);
    }

    const colStart = tile.x >>> DIRTY_TILE_SHIFT;
    const colEnd = (endX - 1) >>> DIRTY_TILE_SHIFT;
    const rowStart = tile.y >>> DIRTY_TILE_SHIFT;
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

  #paintFrame(now: number): void {
    this.#frameRequested = false;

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

    const keepAnimating = this.#overlay.render(
      now,
      this.#fractalCanvas.width,
      this.#fractalCanvas.height,
    );
    if (keepAnimating) {
      this.#scheduleFrame();
    }
  }

  #flushDirtyTiles(): void {
    if (this.#dirtyTileCount === 0) {
      return;
    }
    if (this.#dirtyTileCount * 2 >= this.#dirtyTileGrid.length) {
      this.#fractalContext.putImageData(
        this.#imageData,
        0,
        0,
        this.#dirtyMinX,
        this.#dirtyMinY,
        this.#dirtyMaxX - this.#dirtyMinX,
        this.#dirtyMaxY - this.#dirtyMinY,
      );
      this.#dirtyTileGrid.fill(0);
    } else {
      this.#flushHorizontalDirtyStrips();
    }
    this.#dirtyTileCount = 0;
  }

  #flushHorizontalDirtyStrips(): void {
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
          this.#imageData,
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

  #scheduleFrame(): void {
    if (this.#frameRequested) return;
    this.#frameRequested = true;
    this.#scheduleAnimationFrame(this.#renderFrame);
  }
}
