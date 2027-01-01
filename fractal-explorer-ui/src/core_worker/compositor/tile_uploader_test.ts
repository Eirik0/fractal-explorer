import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { TILE_STEP_SHIFT } from "../frame_api.ts";
import { type DecodedTile } from "../frame_decoder.ts";
import { TileSurfaceUploader } from "./tile_uploader.ts";

interface RecordedPut {
  readonly dx: number;
  readonly dy: number;
  readonly dirtyWidth: number;
  readonly dirtyHeight: number;
  readonly width: number;
  readonly height: number;
  readonly pixels: Uint32Array;
}

interface RecordedDraw {
  readonly sourceWidth: number;
  readonly sourceHeight: number;
  readonly dx: number;
  readonly dy: number;
  readonly dw: number;
  readonly dh: number;
  readonly smoothing: boolean;
}

class FakeUploaderContext {
  public readonly puts: RecordedPut[] = [];
  public readonly draws: RecordedDraw[] = [];
  public imageSmoothingEnabled = true;

  public createImageData(width: number, height: number): ImageData {
    return {
      data: new Uint8ClampedArray(width * height * 4),
      width,
      height,
    } as unknown as ImageData;
  }

  public putImageData(imageData: ImageData, ...coords: readonly number[]): void {
    this.puts.push({
      dx: coords[0] ?? 0,
      dy: coords[1] ?? 0,
      dirtyWidth: coords[4] ?? imageData.width,
      dirtyHeight: coords[5] ?? imageData.height,
      width: imageData.width,
      height: imageData.height,
      pixels: new Uint32Array(imageData.data.buffer).slice(),
    });
  }

  public drawImage(_source: unknown, ...coords: readonly number[]): void {
    this.draws.push({
      sourceWidth: coords[2] ?? 0,
      sourceHeight: coords[3] ?? 0,
      dx: coords[4] ?? 0,
      dy: coords[5] ?? 0,
      dw: coords[6] ?? 0,
      dh: coords[7] ?? 0,
      smoothing: this.imageSmoothingEnabled,
    });
  }
}

class FakeUploaderCanvas {
  public readonly context = new FakeUploaderContext();
  public width: number;
  public height: number;

  constructor(width: number, height: number) {
    this.width = width;
    this.height = height;
  }

  public getContext(kind: string): FakeUploaderContext | undefined {
    return kind === "2d" ? this.context : undefined;
  }
}

void describe("TileSurfaceUploader", () => {
  void it("blits decoded native tiles across 64-row strips and scales coarse tiles with nearest-neighbor", () => {
    const scratchCanvases: FakeUploaderCanvas[] = [];
    const uploader = new TileSurfaceUploader((width, height) => {
      const canvas = new FakeUploaderCanvas(width, height);
      scratchCanvases.push(canvas);
      return canvas as unknown as OffscreenCanvas;
    });
    const destination = new FakeUploaderContext();
    const destinationContext = destination as unknown as OffscreenCanvasRenderingContext2D;

    // Tall 130-row native tile chunks into 64 + 64 + 2 row strips without allocating a full surface.
    const nativePixels = new Uint32Array(32 * 130);
    nativePixels[0] = 0xff11_2233;
    nativePixels[64 * 32] = 0xff44_5566;
    nativePixels[128 * 32] = 0xff77_8899;
    const nativeTile: DecodedTile = {
      x: 16,
      y: 0,
      width: 32,
      height: 130,
      step: 1,
      pixels: nativePixels,
    };
    uploader.blitDecodedTiles(destinationContext, 128, 160, [nativeTile]);
    assert.equal(destination.puts.length, 3);
    const [firstPut, secondPut, thirdPut] = destination.puts;
    assert.ok(firstPut && secondPut && thirdPut);
    assert.equal(firstPut.dirtyHeight, 64);
    assert.equal(firstPut.pixels[0], 0xff11_2233);
    assert.equal(secondPut.dy, 64);
    assert.equal(secondPut.pixels[0], 0xff44_5566);
    assert.equal(thirdPut.dy, 128);
    assert.equal(thirdPut.dirtyHeight, 2);
    assert.equal(thirdPut.pixels[0], 0xff77_8899);
    assert.equal(scratchCanvases.length, 0);

    // Coarse step=8 tile on a 130x70 viewport allocates one lazy scratch canvas and disables smoothing.
    const coarseTile: DecodedTile = {
      x: 128,
      y: 64,
      width: 2,
      height: 6,
      step: 8,
      pixels: new Uint32Array([0xffaa_bbcc]),
    };
    uploader.blitDecodedTiles(destinationContext, 130, 70, [coarseTile]);
    assert.equal(scratchCanvases.length, 1);
    const scratch = scratchCanvases[0];
    assert.ok(scratch);
    assert.equal(scratch.width, 65);
    assert.equal(scratch.height, 35);
    assert.equal(scratch.context.puts[0]?.pixels[0], 0xffaa_bbcc);
    assert.deepEqual(destination.draws[0], {
      sourceWidth: 1,
      sourceHeight: 1,
      dx: 128,
      dy: 64,
      dw: 8,
      dh: 8,
      smoothing: false,
    });
  });

  void it("blits strided SharedArrayBuffer tiles with rowStride > width and pixel offsets", () => {
    const scratchCanvases: FakeUploaderCanvas[] = [];
    const uploader = new TileSurfaceUploader((width, height) => {
      const canvas = new FakeUploaderCanvas(width, height);
      scratchCanvases.push(canvas);
      return canvas as unknown as OffscreenCanvas;
    });
    const destination = new FakeUploaderContext();
    const destinationContext = destination as unknown as OffscreenCanvasRenderingContext2D;

    const stride = 20;
    const pixelOffset = 8;
    const pixels = new Uint32Array(pixelOffset + stride * 16);
    // Native 4x2 tile at (2, 1)
    pixels[pixelOffset + 1 * stride + 2] = 0xff01_0203;
    pixels[pixelOffset + 2 * stride + 5] = 0xff04_0506;
    // Coarse step=4 tile at (8, 8) covering 8x8 (2x2 coarse samples at (8,8), (12,8), (8,12), (12,12))
    pixels[pixelOffset + 8 * stride + 8] = 0xff10_2030;
    pixels[pixelOffset + 8 * stride + 12] = 0xff40_5060;
    pixels[pixelOffset + 12 * stride + 8] = 0xff70_8090;
    pixels[pixelOffset + 12 * stride + 12] = 0xffa0_b0c0;

    const packedStep4Width8 = (8 | (2 << TILE_STEP_SHIFT)) >>> 0;
    uploader.blitStridedTiles(destinationContext, {
      width: 16,
      height: 16,
      pixels,
      pixelsWordOffset: pixelOffset,
      stridePixels: stride,
      tiles: new Uint32Array([2, 1, 4, 2, 8, 8, packedStep4Width8, 8]),
      tileCount: 2,
    });

    assert.equal(destination.puts.length, 1);
    const nativePut = destination.puts[0];
    assert.ok(nativePut);
    assert.equal(nativePut.dx, 2);
    assert.equal(nativePut.dy, 1);
    assert.equal(nativePut.pixels[0], 0xff01_0203);
    assert.equal(nativePut.pixels[16 + 3], 0xff04_0506);

    const scratch = scratchCanvases[0];
    assert.ok(scratch);
    const scratchPut = scratch.context.puts[0];
    assert.ok(scratchPut);
    assert.equal(scratchPut.pixels[0], 0xff10_2030);
    assert.equal(scratchPut.pixels[1], 0xff40_5060);
    assert.equal(scratchPut.pixels[scratch.width], 0xff70_8090);
    assert.equal(scratchPut.pixels[scratch.width + 1], 0xffa0_b0c0);
    assert.deepEqual(destination.draws[0], {
      sourceWidth: 2,
      sourceHeight: 2,
      dx: 8,
      dy: 8,
      dw: 8,
      dh: 8,
      smoothing: false,
    });
  });
});
