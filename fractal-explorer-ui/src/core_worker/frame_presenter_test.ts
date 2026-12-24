import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { EMPTY_WORDS, type DecodedFrame } from "./frame_decoder.ts";
import { FramePresenter } from "./frame_presenter.ts";

interface PutImageDataRecord {
  readonly pixels: readonly number[];
  readonly dx: number;
  readonly dy: number;
  readonly dirtyX: number;
  readonly dirtyY: number;
  readonly dirtyWidth: number;
  readonly dirtyHeight: number;
}

class FakePresenterContext2d {
  public readonly putCalls: PutImageDataRecord[] = [];
  public clearCalls = 0;
  public strokeCalls = 0;

  public createImageData(width: number, height: number): ImageData {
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
      dx,
      dy,
      dirtyX,
      dirtyY,
      dirtyWidth,
      dirtyHeight,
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
    passIndex: 5,
    completedPasses: 32,
    enabledPasses: 32,
    width: 4,
    height: 4,
    viewportPose: { centerX: 0, centerY: 0, scaleInv: 1, rotation: 0 },
    workers: EMPTY_WORDS,
    splits: EMPTY_WORDS,
    completed: EMPTY_WORDS,
    tiles: [],
    ...overrides,
  };
}

function solidTile(x: number, y: number, width: number, height: number, color: number) {
  return { x, y, width, height, pixels: new Uint32Array(width * height).fill(color) };
}

void describe("FramePresenter", () => {
  void it("falls back to a single bounding-box putImageData when at least half of tiles are dirty and emits one FrameAck per paint", () => {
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

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 1,
        tiles: [
          { x: 1, y: 0, width: 1, height: 2, pixels: new Uint32Array([0xff00_0011, 0xff00_0022]) },
        ],
      }),
    );
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 2,
        tiles: [
          { x: 2, y: 2, width: 2, height: 1, pixels: new Uint32Array([0xff00_0033, 0xff00_0044]) },
        ],
      }),
    );

    assert.deepEqual(acknowledged, []);
    assert.equal(presenter.paint(16), false);

    assert.deepEqual(acknowledged, [2]);
    assert.equal(fractalCanvas.context.putCalls.length, 1);
    const blit = fractalCanvas.context.putCalls[0];
    assert.ok(blit);
    assert.equal(blit.dirtyX, 1);
    assert.equal(blit.dirtyY, 0);
    assert.equal(blit.dirtyWidth, 3);
    assert.equal(blit.dirtyHeight, 3);
    assert.equal(blit.pixels[1], 0xff00_0011);
    assert.equal(blit.pixels[5], 0xff00_0022);
    assert.equal(blit.pixels[10], 0xff00_0033);
    assert.equal(blit.pixels[11], 0xff00_0044);
  });

  void it("merges sparse contiguous dirty tiles into horizontal strips instead of uploading the full viewport", () => {
    // 256x256 -> 4x4 grid (16 tiles). Marking 3 tiles (< 50%) should produce 2 horizontal strips:
    // row 0 cols 0..2 -> (0, 0, 128, 64) and row 3 col 3 -> (192, 192, 64, 64).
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

    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 3,
        width: 256,
        height: 256,
        tiles: [
          solidTile(0, 0, 64, 64, 0xff00_00aa),
          solidTile(64, 0, 64, 64, 0xff00_00bb),
          solidTile(192, 192, 64, 64, 0xff00_00cc),
        ],
      }),
    );

    assert.equal(presenter.paint(32), false);
    assert.deepEqual(acknowledged, [3]);
    assert.equal(fractalCanvas.context.putCalls.length, 2);
    assert.deepEqual(
      fractalCanvas.context.putCalls.map(({ dirtyX, dirtyY, dirtyWidth, dirtyHeight }) => ({
        dirtyX,
        dirtyY,
        dirtyWidth,
        dirtyHeight,
      })),
      [
        { dirtyX: 0, dirtyY: 0, dirtyWidth: 128, dirtyHeight: 64 },
        { dirtyX: 192, dirtyY: 192, dirtyWidth: 64, dirtyHeight: 64 },
      ],
    );

    // Dense update (8 of 16 tiles == 50%) falls back to one bounding-box upload.
    fractalCanvas.context.putCalls.length = 0;
    const denseTiles = [];
    for (let tileY = 0; tileY < 2; tileY += 1) {
      for (let tileX = 0; tileX < 4; tileX += 1) {
        denseTiles.push(solidTile(tileX * 64, tileY * 64, 64, 64, 0xff00_00dd));
      }
    }
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 4,
        width: 256,
        height: 256,
        tiles: denseTiles,
      }),
    );
    assert.equal(presenter.paint(48), false);
    assert.equal(fractalCanvas.context.putCalls.length, 1);
    const fullBlit = fractalCanvas.context.putCalls[0];
    assert.ok(fullBlit);
    assert.equal(fullBlit.dirtyX, 0);
    assert.equal(fullBlit.dirtyY, 0);
    assert.equal(fullBlit.dirtyWidth, 256);
    assert.equal(fullBlit.dirtyHeight, 128);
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
    presenter.applyFrame(
      makeDecodedFrame({
        frameSeq: 5,
        width: 4,
        height: 4,
        tiles: [{ x: 0, y: 0, width: 1, height: 1, pixels: new Uint32Array([0xffff_ffff]) }],
      }),
    );

    assert.equal(presenter.paint(700), false);

    assert.equal(fractalCanvas.context.putCalls.length, 0);
    assert.deepEqual(acknowledged, [1, 5]);
  });

  void it("blits dirty tiles directly from strided SharedArrayBuffer linear memory without staging", () => {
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

    const sharedArrayBuffer = new SharedArrayBuffer((16 + 256 * 256) * 4);
    const linearWords = new Uint32Array(sharedArrayBuffer);
    const pixelWordOffset = 16;
    // Paint pixel (1, 2) inside tile (0, 0, 64, 64) and pixel (200, 200) inside tile (192, 192, 64, 64).
    linearWords[pixelWordOffset + 2 * 256 + 1] = 0xff11_2233;
    linearWords[pixelWordOffset + 200 * 256 + 200] = 0xff44_5566;

    presenter.applyStridedFrame({
      frameSeq: 9,
      renderId: 2,
      width: 256,
      height: 256,
      pixels: linearWords,
      pixelsWordOffset: pixelWordOffset,
      stridePixels: 256,
      tiles: new Uint32Array([0, 0, 64, 64, 192, 192, 64, 64]),
      tileCount: 2,
      workers: EMPTY_WORDS,
      splits: EMPTY_WORDS,
      completed: EMPTY_WORDS,
    });

    assert.equal(presenter.paint(16), false);
    assert.deepEqual(acknowledged, [9]);
    assert.equal(fractalCanvas.context.putCalls.length, 2);
    const first = fractalCanvas.context.putCalls[0];
    assert.ok(first);
    assert.equal(first.dirtyX, 0);
    assert.equal(first.dirtyY, 0);
    assert.equal(first.dirtyWidth, 64);
    assert.equal(first.dirtyHeight, 64);
    assert.equal(first.pixels[2 * 256 + 1], 0xff11_2233);
    assert.equal(first.pixels[200 * 256 + 200], 0xff44_5566);

    // Resize clears canvas dimensions to 0 before allocating replacement backing store.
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
    presenter.resizeFractal(128, 128);
    assert.deepEqual(widthTransitions, [0, 128]);
  });
});
