import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  DEFAULT_OVERLAY_FADE_MS,
  OVERLAY_COLOR_MONOCHROME,
} from "../core_protocol/transport_api.ts";
import { DIRTY_TILE_SIZE, TILE_STEP_SHIFT } from "./frame_api.ts";
import { EMPTY_WORDS, type DecodedFrame } from "./frame_decoder.ts";
import { FramePresenter } from "./frame_presenter.ts";

interface PutImageDataRecord {
  readonly pixels: readonly number[];
  readonly imageWidth: number;
  readonly imageHeight: number;
  readonly dx: number;
  readonly dy: number;
  readonly dirtyX: number;
  readonly dirtyY: number;
  readonly dirtyWidth: number;
  readonly dirtyHeight: number;
}

interface DrawImageRecord {
  readonly source: FakePresenterCanvas;
  readonly sx: number;
  readonly sy: number;
  readonly sw: number;
  readonly sh: number;
  readonly dx: number;
  readonly dy: number;
  readonly dw: number;
  readonly dh: number;
  readonly smoothing: boolean;
}

class FakePresenterContext2d {
  public readonly putCalls: PutImageDataRecord[] = [];
  public readonly drawCalls: DrawImageRecord[] = [];
  public readonly createdImageDataSizes: (readonly [number, number])[] = [];
  public clearCalls = 0;
  public strokeCalls = 0;
  public imageSmoothingEnabled = true;

  public createImageData(width: number, height: number): ImageData {
    this.createdImageDataSizes.push([width, height]);
    return {
      data: new Uint8ClampedArray(width * height * 4),
      width,
      height,
    } as unknown as ImageData;
  }

  public putImageData(imageData: ImageData, ...coords: readonly number[]): void {
    const [dx = 0, dy = 0, dirtyX = 0, dirtyY = 0, dirtyWidth = 0, dirtyHeight = 0] = coords;
    this.putCalls.push({
      pixels: [...new Uint32Array(imageData.data.buffer)],
      imageWidth: imageData.width,
      imageHeight: imageData.height,
      dx,
      dy,
      dirtyX,
      dirtyY,
      dirtyWidth,
      dirtyHeight,
    });
  }

  public drawImage(source: FakePresenterCanvas, ...coords: readonly number[]): void {
    const [sx = 0, sy = 0, sw = 0, sh = 0, dx = 0, dy = 0, dw = 0, dh = 0] = coords;
    this.drawCalls.push({
      source,
      sx,
      sy,
      sw,
      sh,
      dx,
      dy,
      dw,
      dh,
      smoothing: this.imageSmoothingEnabled,
    });
  }

  public clearRect(): void {
    this.clearCalls += 1;
  }

  public beginPath(): void {}

  public moveTo(): void {}

  public lineTo(): void {}

  public rect(): void {}

  public arc(): void {}

  public fill(): void {}

  public stroke(): void {
    this.strokeCalls += 1;
  }
}

class FakePresenterCanvas {
  public readonly context = new FakePresenterContext2d();
  public width: number;
  public height: number;

  constructor(width: number, height: number) {
    this.width = width;
    this.height = height;
  }

  public getContext(kind: string): FakePresenterContext2d | undefined {
    return kind === "2d" ? this.context : undefined;
  }
}

function makeDecodedFrame(
  overrides: Partial<DecodedFrame> & { readonly frameSeq: number },
): DecodedFrame {
  return {
    renderId: 1,
    acknowledgedSeq: 1,
    passIndex: 6,
    completedPasses: 64,
    enabledPasses: 64,
    passProgress: [0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0],
    width: 4,
    height: 4,
    viewportPose: { centerX: 0, centerY: 0, scaleInv: 1, rotation: 0 },
    surfaceEpoch: 1,
    panX: 0,
    panY: 0,
    workers: EMPTY_WORDS,
    splits: EMPTY_WORDS,
    completed: EMPTY_WORDS,
    tiles: [],
    ...overrides,
  };
}

function solidTile(x: number, y: number, width: number, height: number, color: number) {
  return { x, y, width, height, step: 1, pixels: new Uint32Array(width * height).fill(color) };
}

void describe("FramePresenter", () => {
  void it("blits step=1 tiles directly in bounded 64-row strips and emits one FrameAck per paint", () => {
    const fractalCanvas = new FakePresenterCanvas(256, 256);
    const overlayCanvas = new FakePresenterCanvas(256, 256);
    const acknowledged: number[] = [];

    const presenter = new FramePresenter({
      fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
      overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
      pixelRatio: 1,
      onFramePainted: seq => {
        acknowledged.push(seq);
      },
    });

    // Zero eager full-res CPU ImageData allocation on construction.
    assert.deepEqual(fractalCanvas.context.createdImageDataSizes, []);

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        width: 256,
        height: 256,
        tiles: [solidTile(0, 0, 256, 128, 0xff00_00aa)],
      }),
    );
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        width: 256,
        height: 256,
        tiles: [solidTile(192, 192, 64, 64, 0xff00_00cc)],
      }),
    );

    assert.deepEqual(acknowledged, []);
    assert.equal(presenter.paint(16), false);

    // Strip ImageData is capped at width x DIRTY_TILE_SIZE (64 rows), never 256x256.
    assert.deepEqual(fractalCanvas.context.createdImageDataSizes, [[256, DIRTY_TILE_SIZE]]);
    assert.deepEqual(acknowledged, [2]);
    assert.deepEqual(
      fractalCanvas.context.putCalls.map(({ dx, dy, dirtyX, dirtyY, dirtyWidth, dirtyHeight }) => ({
        dx,
        dy,
        dirtyX,
        dirtyY,
        dirtyWidth,
        dirtyHeight,
      })),
      [
        { dx: 0, dy: 0, dirtyX: 0, dirtyY: 0, dirtyWidth: 256, dirtyHeight: 64 },
        { dx: 0, dy: 64, dirtyX: 0, dirtyY: 0, dirtyWidth: 256, dirtyHeight: 64 },
        { dx: 192, dy: 192, dirtyX: 0, dirtyY: 0, dirtyWidth: 64, dirtyHeight: 64 },
      ],
    );
    assert.equal(fractalCanvas.context.putCalls[0]?.pixels[0], 0xff00_00aa);
    assert.equal(fractalCanvas.context.putCalls[2]?.pixels[0], 0xff00_00cc);
  });

  void it("scales up coarse WebSocket tiles via bounded scratch OffscreenCanvas with exact edge alignment", () => {
    const fractalCanvas = new FakePresenterCanvas(130, 70);
    const overlayCanvas = new FakePresenterCanvas(130, 70);
    const scratchCanvases: FakePresenterCanvas[] = [];

    const presenter = new FramePresenter({
      fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
      overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
      pixelRatio: 1,
      onFramePainted: () => {},
      createScratchCanvas: (width, height) => {
        const scratch = new FakePresenterCanvas(width, height);
        scratchCanvases.push(scratch);
        return scratch as unknown as OffscreenCanvas;
      },
    });

    // Full-viewport step=64 tile on 130x70 -> grid 3x2 drawn into 192x128 (canvas clips at 130x70
    // so blocks stay 64.00 px with 0.0 px jump).
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        width: 130,
        height: 70,
        tiles: [
          {
            x: 0,
            y: 0,
            width: 130,
            height: 70,
            step: 64,
            pixels: new Uint32Array([
              0xff00_0001, 0xff00_0002, 0xff00_0003, 0xff00_0004, 0xff00_0005, 0xff00_0006,
            ]),
          },
        ],
      }),
    );
    assert.equal(presenter.paint(16), false);

    assert.equal(scratchCanvases.length, 1);
    const scratch = scratchCanvases[0];
    assert.ok(scratch);
    assert.equal(scratch.width, 65);
    assert.equal(scratch.height, 35);
    assert.equal(scratch.context.putCalls.length, 1);
    const scratchPut = scratch.context.putCalls[0];
    assert.ok(scratchPut);
    assert.equal(scratchPut.dirtyWidth, 3);
    assert.equal(scratchPut.dirtyHeight, 2);
    assert.equal(scratchPut.pixels[0], 0xff00_0001);
    assert.equal(scratchPut.pixels[65], 0xff00_0004);

    assert.equal(fractalCanvas.context.drawCalls.length, 1);
    const draw = fractalCanvas.context.drawCalls[0];
    assert.ok(draw);
    assert.equal(draw.smoothing, false);
    assert.deepEqual(
      {
        sx: draw.sx,
        sy: draw.sy,
        sw: draw.sw,
        sh: draw.sh,
        dx: draw.dx,
        dy: draw.dy,
        dw: draw.dw,
        dh: draw.dh,
      },
      { sx: 0, sy: 0, sw: 3, sh: 2, dx: 0, dy: 0, dw: 192, dh: 128 },
    );
  });

  void it("stamps queued overlay telemetry with the unified rAF timestamp and acknowledges stale-size frames", () => {
    const fractalCanvas = new FakePresenterCanvas(4, 4);
    const overlayCanvas = new FakePresenterCanvas(4, 4);
    const acknowledged: number[] = [];

    const presenter = new FramePresenter({
      fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
      overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
      pixelRatio: 1,
      onFramePainted: seq => {
        acknowledged.push(seq);
      },
    });

    presenter.setIndicators({
      highContrast: false,
      renderIndicator: false,
      cursorTrails: false,
      activeRegions: false,
      splitIndicator: true,
      completionIndicator: false,
      colorMode: OVERLAY_COLOR_MONOCHROME,
      fadeDurationMs: DEFAULT_OVERLAY_FADE_MS,
    });

    // Queue split telemetry and advance rAF timestamps explicitly to verify unified rAF fade clock.
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        splits: new Uint32Array([0, 0, 0, 2, 4, 1, 2, 0, 2, 4]),
      }),
    );
    assert.equal(presenter.paint(100), true);
    assert.equal(overlayCanvas.context.strokeCalls > 0, true);
    // 550 ms later (at 650), the batch expires cleanly on the same clock.
    assert.equal(presenter.paint(650), false);

    assert.equal(presenter.resizeFractal(8, 8), true);
    assert.equal(presenter.resizeFractal(8, 8), false);
    // Canvas retains previous 4x4 bitmap until the first matching 8x8 pixel frame paints.
    assert.equal(fractalCanvas.width, 4);
    assert.equal(fractalCanvas.height, 4);

    // Stale-size frame is ignored for blitting while still emitting FrameAck.
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 5,
        width: 4,
        height: 4,
        tiles: [solidTile(0, 0, 1, 1, 0xffff_ffff)],
      }),
    );

    assert.equal(presenter.paint(700), false);
    assert.equal(fractalCanvas.width, 4);
    assert.equal(fractalCanvas.context.putCalls.length, 0);
    assert.deepEqual(acknowledged, [1, 5]);

    // A matching-size 0-tile telemetry frame keeps the stretched previous bitmap intact.
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 6,
        width: 8,
        height: 8,
        tiles: [],
      }),
    );
    assert.equal(presenter.paint(716), false);
    assert.equal(fractalCanvas.width, 4);
    assert.deepEqual(acknowledged, [1, 5, 6]);

    // First matching-size pixel frame queues without blanking the canvas until paint().
    const widthTransitions: number[] = [];
    let currentWidth = fractalCanvas.width;
    Object.defineProperty(fractalCanvas, "width", {
      get: () => currentWidth,
      set: (next: number) => {
        widthTransitions.push(next);
        currentWidth = next;
      },
      configurable: true,
    });
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 7,
        width: 8,
        height: 8,
        tiles: [solidTile(0, 0, 8, 8, 0xff12_3456)],
      }),
    );
    assert.deepEqual(widthTransitions, []);
    assert.equal(fractalCanvas.height, 4);
    assert.equal(presenter.paint(732), false);
    assert.deepEqual(widthTransitions, [0, 8]);
    assert.equal(fractalCanvas.height, 8);
    assert.equal(fractalCanvas.context.putCalls.length, 1);
    assert.equal(fractalCanvas.context.putCalls[0]?.pixels[0], 0xff12_3456);
    assert.deepEqual(acknowledged, [1, 5, 6, 7]);
  });

  void it("preserves the prior canvas bitmap if another resize lands between applyFrame and rAF paint", () => {
    const fractalCanvas = new FakePresenterCanvas(4, 4);
    const overlayCanvas = new FakePresenterCanvas(4, 4);
    const acknowledged: number[] = [];

    const presenter = new FramePresenter({
      fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
      overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
      pixelRatio: 1,
      onFramePainted: seq => {
        acknowledged.push(seq);
      },
    });

    const widthTransitions: number[] = [];
    let currentWidth = fractalCanvas.width;
    Object.defineProperty(fractalCanvas, "width", {
      get: () => currentWidth,
      set: (next: number) => {
        widthTransitions.push(next);
        currentWidth = next;
      },
      configurable: true,
    });

    assert.equal(presenter.resizeFractal(8, 8), true);
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        width: 8,
        height: 8,
        tiles: [solidTile(0, 0, 8, 8, 0xff11_1111)],
      }),
    );
    // Another resize lands before rAF: queued tiles are dropped and the 4x4 canvas stays intact.
    assert.equal(presenter.resizeFractal(12, 12), true);
    assert.equal(presenter.paint(16), false);
    assert.deepEqual(widthTransitions, []);
    assert.equal(fractalCanvas.width, 4);
    assert.equal(fractalCanvas.height, 4);
    assert.equal(fractalCanvas.context.putCalls.length, 0);
    assert.deepEqual(acknowledged, [1]);

    // First matching 12x12 frame commits the resize atomically on paint().
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        width: 12,
        height: 12,
        tiles: [solidTile(0, 0, 12, 12, 0xff22_2222)],
      }),
    );
    assert.deepEqual(widthTransitions, []);
    assert.equal(presenter.paint(32), false);
    assert.deepEqual(widthTransitions, [0, 12]);
    assert.equal(fractalCanvas.height, 12);
    assert.equal(fractalCanvas.context.putCalls.length, 1);
    assert.equal(fractalCanvas.context.putCalls[0]?.pixels[0], 0xff22_2222);
    assert.deepEqual(acknowledged, [1, 2]);
  });

  void it("blits fine and coarse strided SharedArrayBuffer tiles directly and commits deferred canvas resize on first matching pixel frame", () => {
    const fractalCanvas = new FakePresenterCanvas(256, 256);
    const overlayCanvas = new FakePresenterCanvas(256, 256);
    const scratchCanvases: FakePresenterCanvas[] = [];
    const acknowledged: number[] = [];

    const presenter = new FramePresenter({
      fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
      overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
      pixelRatio: 1,
      onFramePainted: seq => {
        acknowledged.push(seq);
      },
      createScratchCanvas: (width, height) => {
        const scratch = new FakePresenterCanvas(width, height);
        scratchCanvases.push(scratch);
        return scratch as unknown as OffscreenCanvas;
      },
    });

    const sharedArrayBuffer = new SharedArrayBuffer((16 + 256 * 256) * 4);
    const linearWords = new Uint32Array(sharedArrayBuffer);
    const pixelWordOffset = 16;
    // Tile 0 (step=1): pixel (1, 2) inside (0, 0, 64, 64).
    linearWords[pixelWordOffset + 2 * 256 + 1] = 0xff11_2233;
    // Tile 1 (step=64, log2 code=6): top-left pixel (192, 192) inside (192, 192, 64, 64).
    linearWords[pixelWordOffset + 192 * 256 + 192] = 0xff44_5566;
    const packedCoarse64 = (64 | (6 << TILE_STEP_SHIFT)) >>> 0;

    presenter.applyStridedFrame({
      frameSeq: 9,
      renderId: 2,
      surfaceEpoch: 1,
      panX: 0,
      panY: 0,
      width: 256,
      height: 256,
      pixels: linearWords,
      pixelsWordOffset: pixelWordOffset,
      stridePixels: 256,
      tiles: new Uint32Array([0, 0, 64, 64, 192, 192, packedCoarse64, 64]),
      tileCount: 2,
      workers: EMPTY_WORDS,
      splits: EMPTY_WORDS,
      completed: EMPTY_WORDS,
    });

    assert.equal(presenter.paint(16), false);
    assert.deepEqual(acknowledged, [9]);
    assert.equal(fractalCanvas.context.putCalls.length, 1);
    const fineBlit = fractalCanvas.context.putCalls[0];
    assert.ok(fineBlit);
    assert.equal(fineBlit.dx, 0);
    assert.equal(fineBlit.dy, 0);
    assert.equal(fineBlit.dirtyWidth, 64);
    assert.equal(fineBlit.dirtyHeight, 64);
    assert.equal(fineBlit.pixels[2 * 256 + 1], 0xff11_2233);

    assert.equal(fractalCanvas.context.drawCalls.length, 1);
    const coarseDraw = fractalCanvas.context.drawCalls[0];
    assert.ok(coarseDraw);
    assert.equal(coarseDraw.dx, 192);
    assert.equal(coarseDraw.dy, 192);
    assert.equal(coarseDraw.dw, 64);
    assert.equal(coarseDraw.dh, 64);
    assert.equal(scratchCanvases[0]?.context.putCalls[0]?.pixels[0], 0xff44_5566);

    // Deferred resize leaves canvas untouched across resize and 0-tile frames, then commits
    // directly on the first matching-size pixel frame inside rAF without staging detached tiles.
    const widthTransitions: number[] = [];
    let currentWidth = fractalCanvas.width;
    Object.defineProperty(fractalCanvas, "width", {
      get: () => currentWidth,
      set: (next: number) => {
        widthTransitions.push(next);
        currentWidth = next;
      },
      configurable: true,
    });
    assert.equal(presenter.resizeFractal(128, 128), true);
    assert.deepEqual(widthTransitions, []);

    const resizedPixels = new Uint32Array(new SharedArrayBuffer((16 + 128 * 128) * 4));
    resizedPixels[16] = 0xff77_8899;
    presenter.applyStridedFrame({
      frameSeq: 10,
      renderId: 3,
      surfaceEpoch: 2,
      panX: 0,
      panY: 0,
      width: 128,
      height: 128,
      pixels: resizedPixels,
      pixelsWordOffset: 16,
      stridePixels: 128,
      tiles: EMPTY_WORDS,
      tileCount: 0,
      workers: EMPTY_WORDS,
      splits: EMPTY_WORDS,
      completed: EMPTY_WORDS,
    });
    assert.deepEqual(widthTransitions, []);

    presenter.applyStridedFrame({
      frameSeq: 11,
      renderId: 3,
      surfaceEpoch: 2,
      panX: 0,
      panY: 0,
      width: 128,
      height: 128,
      pixels: resizedPixels,
      pixelsWordOffset: 16,
      stridePixels: 128,
      tiles: new Uint32Array([0, 0, packedCoarse64, 64]),
      tileCount: 1,
      workers: EMPTY_WORDS,
      splits: EMPTY_WORDS,
      completed: EMPTY_WORDS,
    });
    // Pixel data is blitted immediately during applyStridedFrame, so subsequent SAB reuse is safe.
    resizedPixels[16] = 0;
    assert.deepEqual(widthTransitions, [0, 128]);
    assert.equal(scratchCanvases.at(-1)?.context.putCalls.at(-1)?.pixels[0], 0xff77_8899);
    assert.equal(presenter.paint(32), false);
    assert.deepEqual(acknowledged, [9, 11]);
  });
});
