import { CLIENT_RESIZE, MAX_IMAGE_DIMENSION, MAX_IMAGE_PIXELS } from "./protocol_api.ts";
import { WORKER_OVERLAY_RESIZE, type WorkerMessage } from "./worker/worker_api.ts";
import { postClientMessage } from "./worker/worker_transport.ts";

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
  );
}

export function computeViewportSizes(
  innerWidth: number,
  innerHeight: number,
  pixelRatio: number,
  highDpi: boolean,
): ViewportSizes | undefined {
  const requestedScale = highDpi ? pixelRatio : 1;
  const rawWidth = Math.round(innerWidth * requestedScale);
  const rawHeight = Math.round(innerHeight * requestedScale);
  const overlayWidth = Math.round(innerWidth * pixelRatio);
  const overlayHeight = Math.round(innerHeight * pixelRatio);
  if (rawWidth <= 0 || rawHeight <= 0 || overlayWidth <= 0 || overlayHeight <= 0) {
    return undefined;
  }
  const { width, height } = clampFractalDimensions(rawWidth, rawHeight);
  const effectiveScale =
    width === rawWidth && height === rawHeight ? requestedScale : width / innerWidth;
  return { width, height, overlayWidth, overlayHeight, effectiveScale };
}

export class Viewport {
  readonly #worker: Worker;
  readonly #abort = new AbortController();
  readonly #handleDpiChange = (): void => {
    this.#watchDevicePixelRatio();
    this.#sendResize();
  };
  readonly #sendResize = (): void => {
    const pixelRatio = getDevicePixelRatio();
    const sizes = computeViewportSizes(
      globalThis.innerWidth,
      globalThis.innerHeight,
      pixelRatio,
      this.#highDpi,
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
      const overlayMessage: WorkerMessage = {
        type: WORKER_OVERLAY_RESIZE,
        width: overlayWidth,
        height: overlayHeight,
        pixelRatio,
      };
      this.#worker.postMessage(overlayMessage);
    }

    if (width !== this.#lastWidth || height !== this.#lastHeight) {
      this.#lastWidth = width;
      this.#lastHeight = height;
      postClientMessage(this.#worker, {
        type: CLIENT_RESIZE,
        width,
        height,
      });
    }
  };
  #highDpi = true;
  #scale = 1;
  #lastWidth = 0;
  #lastHeight = 0;
  #lastOverlayWidth = 0;
  #lastOverlayHeight = 0;
  #lastPixelRatio = 0;

  constructor(worker: Worker) {
    this.#worker = worker;
    this.#sendResize();
    globalThis.addEventListener("resize", this.#sendResize, { signal: this.#abort.signal });
    this.#watchDevicePixelRatio();
  }

  public isHighDpi(): boolean {
    return this.#highDpi;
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
    if (this.#abort.signal.aborted) return;
    const mediaQuery = globalThis.matchMedia(
      `(resolution: ${getDevicePixelRatio().toString()}dppx)`,
    );
    mediaQuery.addEventListener("change", this.#handleDpiChange, {
      once: true,
      signal: this.#abort.signal,
    });
  }
}

function clampFractalDimensions(rawWidth: number, rawHeight: number): CanvasDimensions {
  if (
    rawWidth <= MAX_IMAGE_DIMENSION
    && rawHeight <= MAX_IMAGE_DIMENSION
    && rawWidth * rawHeight <= MAX_IMAGE_PIXELS
  ) {
    return { width: rawWidth, height: rawHeight };
  }
  const dimFactor = Math.min(1, MAX_IMAGE_DIMENSION / rawWidth, MAX_IMAGE_DIMENSION / rawHeight);
  const areaFactor = Math.min(1, Math.sqrt(MAX_IMAGE_PIXELS / (rawWidth * rawHeight)));
  const factor = Math.min(dimFactor, areaFactor);
  return {
    width: Math.max(1, Math.min(MAX_IMAGE_DIMENSION, Math.floor(rawWidth * factor))),
    height: Math.max(1, Math.min(MAX_IMAGE_DIMENSION, Math.floor(rawHeight * factor))),
  };
}
