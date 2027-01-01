import { type ViewportPose } from "../../../core_protocol/transport_api.ts";
import { EMPTY_WORDS, type DecodedFrame, type DecodedTile } from "../../frame_decoder.ts";
import { FramePresenter } from "../../frame_presenter.ts";

export interface PutImageDataRecord {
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

export interface DrawImageRecord {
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
  readonly compositeOp: GlobalCompositeOperation;
  readonly transform: readonly [number, number, number, number, number, number];
}

export class FakePresenterContext2d {
  public readonly putCalls: PutImageDataRecord[] = [];
  public readonly drawCalls: DrawImageRecord[] = [];
  public readonly createdImageDataSizes: (readonly [number, number])[] = [];
  public clearCalls = 0;
  public strokeCalls = 0;
  public imageSmoothingEnabled = true;
  public globalCompositeOperation: GlobalCompositeOperation = "source-over";
  #transform: readonly [number, number, number, number, number, number] = [1, 0, 0, 1, 0, 0];

  public setTransform(...values: readonly number[]): void {
    this.#transform = [
      values[0] ?? 1,
      values[1] ?? 0,
      values[2] ?? 0,
      values[3] ?? 1,
      values[4] ?? 0,
      values[5] ?? 0,
    ];
  }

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
    const rect = resolveDrawCoords(source, coords);
    this.drawCalls.push({
      source,
      ...rect,
      smoothing: this.imageSmoothingEnabled,
      compositeOp: this.globalCompositeOperation,
      transform: this.#transform,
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

export class FakePresenterCanvas {
  public readonly context: FakePresenterContext2d = new FakePresenterContext2d();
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

export const DEFAULT_POSE: ViewportPose = {
  centerX: -0.5,
  centerY: 0,
  scaleInv: 0.005,
  rotation: 0,
};
export const PASS_1X_MASK: number = 1 << 6;
export const DEFAULT_ENABLED_MASK: number = (1 << 10) - 1;

export function makeDecodedFrame(
  overrides: Partial<DecodedFrame> & { readonly frameSeq: number },
): DecodedFrame {
  return {
    renderId: 1,
    acknowledgedSeq: 1,
    passIndex: 6,
    completedPasses: PASS_1X_MASK,
    enabledPasses: PASS_1X_MASK,
    passProgress: [0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0],
    width: 4,
    height: 4,
    viewportPose: DEFAULT_POSE,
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

export interface PresenterHarness {
  readonly presenter: FramePresenter;
  readonly fractalCanvas: FakePresenterCanvas;
  readonly overlayCanvas: FakePresenterCanvas;
  readonly offscreenCanvases: FakePresenterCanvas[];
  readonly acknowledged: number[];
}

export function solidTile(
  x: number,
  y: number,
  width: number,
  height: number,
  color: number,
): DecodedTile {
  return { x, y, width, height, step: 1, pixels: new Uint32Array(width * height).fill(color) };
}

export function createPresenterHarness(width: number, height: number): PresenterHarness {
  const fractalCanvas = new FakePresenterCanvas(width, height);
  const overlayCanvas = new FakePresenterCanvas(width, height);
  const offscreenCanvases: FakePresenterCanvas[] = [];
  const acknowledged: number[] = [];

  const presenter = new FramePresenter({
    fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
    overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
    pixelRatio: 1,
    onFramePainted: seq => {
      acknowledged.push(seq);
    },
    createOffscreenCanvas: (surfaceWidth, surfaceHeight) => {
      const surface = new FakePresenterCanvas(surfaceWidth, surfaceHeight);
      offscreenCanvases.push(surface);
      return surface as unknown as OffscreenCanvas;
    },
  });

  return { presenter, fractalCanvas, overlayCanvas, offscreenCanvases, acknowledged };
}

function resolveDrawCoords(source: FakePresenterCanvas, coords: readonly number[]) {
  if (coords.length === 2) {
    return {
      sx: 0,
      sy: 0,
      sw: source.width,
      sh: source.height,
      dx: coordAt(coords, 0),
      dy: coordAt(coords, 1),
      dw: source.width,
      dh: source.height,
    };
  }
  return {
    sx: coordAt(coords, 0),
    sy: coordAt(coords, 1),
    sw: coordAt(coords, 2),
    sh: coordAt(coords, 3),
    dx: coordAt(coords, 4),
    dy: coordAt(coords, 5),
    dw: coordAt(coords, 6),
    dh: coordAt(coords, 7),
  };
}

function coordAt(coords: readonly number[], index: number): number {
  return coords[index] ?? 0;
}
