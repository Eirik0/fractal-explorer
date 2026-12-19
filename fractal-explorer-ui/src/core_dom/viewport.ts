import { assert } from "../core_protocol/assert.ts";
import {
  CLIENT_RESIZE,
  MAX_IMAGE_DIMENSION,
  MAX_IMAGE_PIXELS,
} from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";

export interface CanvasDimensions {
  readonly width: number;
  readonly height: number;
}

export interface ViewportSizes {
  readonly width: number;
  readonly height: number;
  readonly overlayWidth: number;
  readonly overlayHeight: number;
  readonly effectiveScale: number;
}

export function getDevicePixelRatio(): number {
  return globalThis.devicePixelRatio > 0 ? globalThis.devicePixelRatio : 1;
}

export function getInitialCanvasSize(pixelRatio: number): CanvasDimensions {
  return clampFractalDimensions(
    Math.max(1, Math.round(globalThis.innerWidth * pixelRatio)),
    Math.max(1, Math.round(globalThis.innerHeight * pixelRatio)),
    MAX_IMAGE_PIXELS,
  );
}

export function computeViewportSizes(
  innerWidth: number,
  innerHeight: number,
  pixelRatio: number,
  highDpi: boolean,
  maxPixels: number = MAX_IMAGE_PIXELS,
): ViewportSizes | undefined {
  assertValidMaxPixels(maxPixels);
  const requestedScale = highDpi ? pixelRatio : 1;
  const rawWidth = Math.round(innerWidth * requestedScale);
  const rawHeight = Math.round(innerHeight * requestedScale);
  const overlayWidth = Math.round(innerWidth * pixelRatio);
  const overlayHeight = Math.round(innerHeight * pixelRatio);
  if (rawWidth <= 0 || rawHeight <= 0 || overlayWidth <= 0 || overlayHeight <= 0) {
    return undefined;
  }
  const { width, height } = clampFractalDimensions(rawWidth, rawHeight, maxPixels);
  const effectiveScale =
    width === rawWidth && height === rawHeight ? requestedScale : width / innerWidth;
  return { width, height, overlayWidth, overlayHeight, effectiveScale };
}

export class Viewport {
  readonly #transport: RenderTransport;
  readonly #maxPixels: number;
  readonly #abort = new AbortController();
  #highDpi = true;
  #scale = 1;
  #lastWidth = 0;
  #lastHeight = 0;
  #lastOverlayWidth = 0;
  #lastOverlayHeight = 0;
  #lastPixelRatio = 0;

  constructor(transport: RenderTransport, maxPixels: number = MAX_IMAGE_PIXELS) {
    assertValidMaxPixels(maxPixels);
    this.#transport = transport;
    this.#maxPixels = maxPixels;
    this.#sendResize();
    globalThis.addEventListener(
      "resize",
      () => {
        this.#sendResize();
      },
      { signal: this.#abort.signal },
    );
    this.#watchDevicePixelRatio();
  }

  public getScale(): number {
    return this.#scale;
  }

  public setHighDpi(enabled: boolean): void {
    if (this.#highDpi === enabled) return;
    this.#highDpi = enabled;
    this.#sendResize();
  }

  public dispose(): void {
    this.#abort.abort();
  }

  #watchDevicePixelRatio(): void {
    const mediaQuery = globalThis.matchMedia(
      `(resolution: ${getDevicePixelRatio().toString()}dppx)`,
    );
    mediaQuery.addEventListener(
      "change",
      () => {
        this.#watchDevicePixelRatio();
        this.#sendResize();
      },
      {
        once: true,
        signal: this.#abort.signal,
      },
    );
  }

  #sendResize(): void {
    const pixelRatio = getDevicePixelRatio();
    const sizes = computeViewportSizes(
      globalThis.innerWidth,
      globalThis.innerHeight,
      pixelRatio,
      this.#highDpi,
      this.#maxPixels,
    );
    if (!sizes) return;
    const { width, height, overlayWidth, overlayHeight, effectiveScale } = sizes;
    this.#scale = effectiveScale;

    if (
      overlayWidth !== this.#lastOverlayWidth
      || overlayHeight !== this.#lastOverlayHeight
      || pixelRatio !== this.#lastPixelRatio
    ) {
      this.#lastOverlayWidth = overlayWidth;
      this.#lastOverlayHeight = overlayHeight;
      this.#lastPixelRatio = pixelRatio;
      this.#transport.sendOverlayResize({
        width: overlayWidth,
        height: overlayHeight,
        pixelRatio,
      });
    }

    if (width !== this.#lastWidth || height !== this.#lastHeight) {
      this.#lastWidth = width;
      this.#lastHeight = height;
      this.#transport.sendClientMessage({
        type: CLIENT_RESIZE,
        width,
        height,
      });
    }
  }
}

function assertValidMaxPixels(maxPixels: number): void {
  assert(
    Number.isInteger(maxPixels) && maxPixels >= 1 && maxPixels <= MAX_IMAGE_PIXELS,
    "Viewport maxPixels must be an integer within 1..=MAX_IMAGE_PIXELS",
  );
}

function clampFractalDimensions(
  rawWidth: number,
  rawHeight: number,
  maxPixels: number,
): CanvasDimensions {
  if (
    rawWidth <= MAX_IMAGE_DIMENSION
    && rawHeight <= MAX_IMAGE_DIMENSION
    && rawWidth * rawHeight <= maxPixels
  ) {
    return { width: rawWidth, height: rawHeight };
  }
  const dimFactor = Math.min(1, MAX_IMAGE_DIMENSION / rawWidth, MAX_IMAGE_DIMENSION / rawHeight);
  const areaFactor = Math.min(1, Math.sqrt(maxPixels / (rawWidth * rawHeight)));
  const factor = Math.min(dimFactor, areaFactor);
  return {
    width: Math.max(1, Math.min(MAX_IMAGE_DIMENSION, Math.floor(rawWidth * factor))),
    height: Math.max(1, Math.min(MAX_IMAGE_DIMENSION, Math.floor(rawHeight * factor))),
  };
}
