import { assert } from "../../core_protocol/assert.ts";
import { DIRTY_TILE_SIZE, TILE_HEADER_WORDS } from "../frame_api.ts";
import { type DecodedTile, unpackTileStep, unpackTileWidth } from "../frame_decoder.ts";

const STRIP_MAX_ROWS = DIRTY_TILE_SIZE;
const COARSE_SCRATCH_MAX_ROWS = DIRTY_TILE_SIZE;

export interface StridedTileSource {
  readonly width: number;
  readonly height: number;
  readonly pixels: Uint32Array;
  readonly pixelsWordOffset: number;
  readonly stridePixels: number;
  readonly tiles: Uint32Array;
  readonly tileCount: number;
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

/**
 * Direct tile uploader writing native `step == 1` (`<= 960 KiB` 64-row strip) and coarse
 * `step > 1` (`<= 480 KiB` lazy scratch OffscreenCanvas with `imageSmoothingEnabled = false`)
 * tiles onto an offscreen layer context without any full-resolution CPU `ImageData` shadow buffer.
 */
export class TileSurfaceUploader {
  readonly #createOffscreenCanvas: (width: number, height: number) => OffscreenCanvas;

  #stripBuffer: StripBuffer | undefined = undefined;
  #coarseScratch: CoarseScratch | undefined = undefined;

  constructor(createOffscreenCanvas: (width: number, height: number) => OffscreenCanvas) {
    this.#createOffscreenCanvas = createOffscreenCanvas;
  }

  public blitDecodedTiles(
    destination: OffscreenCanvasRenderingContext2D,
    surfaceWidth: number,
    surfaceHeight: number,
    tiles: readonly DecodedTile[],
  ): void {
    for (const tile of tiles) {
      if (tile.step === 1) {
        this.#blitNativeSource({
          destination,
          surfaceWidth,
          surfaceHeight,
          tile,
          pixels: tile.pixels,
          baseOffset: 0,
          rowStride: tile.width,
        });
      } else {
        this.#blitCoarseSource({
          destination,
          surfaceWidth,
          surfaceHeight,
          tile,
          pixels: tile.pixels,
          baseOffset: 0,
          rowStride: Math.ceil(tile.width / tile.step),
          pixelStep: 1,
        });
      }
    }
  }

  public blitStridedTiles(
    destination: OffscreenCanvasRenderingContext2D,
    source: StridedTileSource,
  ): void {
    assert(
      source.stridePixels >= source.width,
      "Strided frame stride must be at least frame width",
    );
    assert(
      source.tiles.length >= source.tileCount * TILE_HEADER_WORDS,
      "Strided frame tile metadata truncated",
    );
    for (let index = 0; index < source.tileCount; index += 1) {
      const tile = readStridedTileMeta(source, index);
      const baseOffset = source.pixelsWordOffset + tile.y * source.stridePixels + tile.x;
      if (tile.step === 1) {
        this.#blitNativeSource({
          destination,
          surfaceWidth: source.width,
          surfaceHeight: source.height,
          tile,
          pixels: source.pixels,
          baseOffset,
          rowStride: source.stridePixels,
        });
      } else {
        this.#blitCoarseSource({
          destination,
          surfaceWidth: source.width,
          surfaceHeight: source.height,
          tile,
          pixels: source.pixels,
          baseOffset,
          rowStride: source.stridePixels * tile.step,
          pixelStep: tile.step,
        });
      }
    }
  }

  #blitNativeSource(options: {
    readonly destination: OffscreenCanvasRenderingContext2D;
    readonly surfaceWidth: number;
    readonly surfaceHeight: number;
    readonly tile: TileRectStep;
    readonly pixels: Uint32Array;
    readonly baseOffset: number;
    readonly rowStride: number;
  }): void {
    const { destination, surfaceWidth, surfaceHeight, tile, pixels, baseOffset, rowStride } =
      options;
    const strip = this.#ensureStripBuffer(destination, surfaceWidth, surfaceHeight);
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
      destination.putImageData(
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

  #blitCoarseSource(options: {
    readonly destination: OffscreenCanvasRenderingContext2D;
    readonly surfaceWidth: number;
    readonly surfaceHeight: number;
    readonly tile: TileRectStep;
    readonly pixels: Uint32Array;
    readonly baseOffset: number;
    readonly rowStride: number;
    readonly pixelStep: number;
  }): void {
    const {
      destination,
      surfaceWidth,
      surfaceHeight,
      tile,
      pixels,
      baseOffset,
      rowStride,
      pixelStep,
    } = options;
    const scratch = this.#ensureCoarseScratch(surfaceWidth, surfaceHeight);
    const gridWidth = Math.ceil(tile.width / tile.step);
    const gridHeight = Math.ceil(tile.height / tile.step);
    const scratchMaxHeight = scratch.imageData.height;

    for (let gridY = 0; gridY < gridHeight; gridY += scratchMaxHeight) {
      const chunkGridHeight = Math.min(scratchMaxHeight, gridHeight - gridY);
      const chunkOffset = baseOffset + gridY * rowStride;
      if (pixelStep === 1 && rowStride === gridWidth) {
        copyPackedCoarseChunk(scratch, pixels, chunkOffset, gridWidth, chunkGridHeight);
      } else {
        copyStridedCoarseChunk({
          scratch,
          pixels,
          chunkOffset,
          rowStride,
          pixelStep,
          gridWidth,
          chunkGridHeight,
        });
      }
      drawCoarseChunk({
        destination,
        surfaceWidth,
        surfaceHeight,
        scratch,
        tile,
        gridY,
        gridWidth,
        chunkGridHeight,
      });
    }
  }

  #ensureStripBuffer(
    context: OffscreenCanvasRenderingContext2D,
    width: number,
    height: number,
  ): StripBuffer {
    const stripHeight = Math.min(height, STRIP_MAX_ROWS);
    if (
      this.#stripBuffer?.imageData.width === width
      && this.#stripBuffer.imageData.height === stripHeight
    ) {
      return this.#stripBuffer;
    }
    this.#stripBuffer = undefined;
    const imageData = context.createImageData(width, stripHeight);
    const strip: StripBuffer = { imageData, words: new Uint32Array(imageData.data.buffer) };
    this.#stripBuffer = strip;
    return strip;
  }

  #ensureCoarseScratch(surfaceWidth: number, surfaceHeight: number): CoarseScratch {
    const scratchWidth = Math.ceil(surfaceWidth / 2);
    const scratchHeight = Math.min(COARSE_SCRATCH_MAX_ROWS, Math.ceil(surfaceHeight / 2));
    if (
      this.#coarseScratch?.canvas.width === scratchWidth
      && this.#coarseScratch.canvas.height === scratchHeight
    ) {
      return this.#coarseScratch;
    }
    if (this.#coarseScratch !== undefined) {
      this.#coarseScratch.canvas.width = 0;
      this.#coarseScratch.canvas.height = 0;
      this.#coarseScratch = undefined;
    }
    const canvas = this.#createOffscreenCanvas(scratchWidth, scratchHeight);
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
}

function drawCoarseChunk(options: {
  readonly destination: OffscreenCanvasRenderingContext2D;
  readonly surfaceWidth: number;
  readonly surfaceHeight: number;
  readonly scratch: CoarseScratch;
  readonly tile: TileRectStep;
  readonly gridY: number;
  readonly gridWidth: number;
  readonly chunkGridHeight: number;
}): void {
  const {
    destination,
    surfaceWidth,
    surfaceHeight,
    scratch,
    tile,
    gridY,
    gridWidth,
    chunkGridHeight,
  } = options;
  scratch.context.putImageData(scratch.imageData, 0, 0, 0, 0, gridWidth, chunkGridHeight);
  destination.imageSmoothingEnabled = false;
  const destinationX = tile.x;
  const destinationY = tile.y + gridY * tile.step;
  const destinationWidth = gridWidth * tile.step;
  const destinationHeight = chunkGridHeight * tile.step;
  assert(
    destinationX + destinationWidth <= tile.x + tile.width || tile.x + tile.width === surfaceWidth,
    "Interior coarse tile width must divide cleanly by step",
  );
  assert(
    destinationY + destinationHeight <= tile.y + tile.height
      || tile.y + tile.height === surfaceHeight,
    "Interior coarse tile height must divide cleanly by step",
  );
  destination.drawImage(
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

function copyStridedCoarseChunk(options: {
  readonly scratch: CoarseScratch;
  readonly pixels: Uint32Array;
  readonly chunkOffset: number;
  readonly rowStride: number;
  readonly pixelStep: number;
  readonly gridWidth: number;
  readonly chunkGridHeight: number;
}): void {
  const { scratch, pixels, chunkOffset, rowStride, pixelStep, gridWidth, chunkGridHeight } =
    options;
  const scratchWidth = scratch.imageData.width;
  for (let row = 0; row < chunkGridHeight; row += 1) {
    const rowBase = chunkOffset + row * rowStride;
    const destinationBase = row * scratchWidth;
    for (let gridX = 0; gridX < gridWidth; gridX += 1) {
      scratch.words[destinationBase + gridX] = pixels[rowBase + gridX * pixelStep] ?? 0;
    }
  }
}

function readStridedTileMeta(source: StridedTileSource, index: number): TileRectStep {
  const base = index * TILE_HEADER_WORDS;
  const x = source.tiles[base] ?? 0;
  const y = source.tiles[base + 1] ?? 0;
  const packedWidth = source.tiles[base + 2] ?? 0;
  const height = source.tiles[base + 3] ?? 0;
  const width = unpackTileWidth(packedWidth);
  const step = unpackTileStep(packedWidth);
  assert(width > 0 && height > 0, "Strided tile dimensions must be positive");
  assert(
    x + width <= source.width && y + height <= source.height,
    "Strided tile exceeds frame bounds",
  );
  return { x, y, width, height, step };
}
