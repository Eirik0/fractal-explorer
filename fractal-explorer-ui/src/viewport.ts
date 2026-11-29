import { type WorkerMessage } from "./api.ts";
import * as Message from "./message.types.ts";

export function getDevicePixelRatio(): number {
  return globalThis.devicePixelRatio > 0 ? globalThis.devicePixelRatio : 1;
}

export function getInitialCanvasSize(pixelRatio: number): [number, number] {
  return [
    Math.max(1, Math.round(globalThis.innerWidth * pixelRatio)),
    Math.max(1, Math.round(globalThis.innerHeight * pixelRatio)),
  ];
}

export function computeViewportSizes(
  innerWidth: number,
  innerHeight: number,
  pixelRatio: number,
  highDpi: boolean,
): [number, number, number, number] | undefined {
  const scale = highDpi ? pixelRatio : 1;
  const width = Math.round(innerWidth * scale);
  const height = Math.round(innerHeight * scale);
  const overlayWidth = Math.round(innerWidth * pixelRatio);
  const overlayHeight = Math.round(innerHeight * pixelRatio);
  if (width <= 0 || height <= 0 || overlayWidth <= 0 || overlayHeight <= 0) {
    return undefined;
  }
  return [width, height, overlayWidth, overlayHeight];
}

export class Viewport {
  private readonly worker_: Worker;
  private highDpi_ = true;
  private lastWidth_ = 0;
  private lastHeight_ = 0;
  private lastOverlayWidth_ = 0;
  private lastOverlayHeight_ = 0;
  private lastPixelRatio_ = 0;

  constructor(worker: Worker) {
    this.worker_ = worker;
    this.sendResize_();
    globalThis.addEventListener("resize", this.sendResize_);
    this.watchDevicePixelRatio_();
  }

  public isHighDpi_(): boolean {
    return this.highDpi_;
  }

  public getScale_(): number {
    return this.highDpi_ ? getDevicePixelRatio() : 1;
  }

  public setHighDpi_(enabled: boolean): void {
    if (this.highDpi_ === enabled) return;
    this.highDpi_ = enabled;
    this.sendResize_();
  }

  private readonly handleDpiChange_ = (): void => {
    this.watchDevicePixelRatio_();
    this.sendResize_();
  };

  private readonly sendResize_ = (): void => {
    const pixelRatio = getDevicePixelRatio();
    const sizes = computeViewportSizes(globalThis.innerWidth, globalThis.innerHeight, pixelRatio, this.highDpi_);
    if (!sizes) return;
    const [width, height, overlayWidth, overlayHeight] = sizes;

    if (
      overlayWidth !== this.lastOverlayWidth_
      || overlayHeight !== this.lastOverlayHeight_
      || pixelRatio !== this.lastPixelRatio_
    ) {
      this.lastOverlayWidth_ = overlayWidth;
      this.lastOverlayHeight_ = overlayHeight;
      this.lastPixelRatio_ = pixelRatio;
      const overlayMessage: WorkerMessage = {
        type: Message.OVERLAY_RESIZE,
        width: overlayWidth,
        height: overlayHeight,
        pixelRatio,
      };
      this.worker_.postMessage(overlayMessage);
    }

    if (width !== this.lastWidth_ || height !== this.lastHeight_) {
      this.lastWidth_ = width;
      this.lastHeight_ = height;
      const resizeMessage: WorkerMessage = {
        type: Message.RESIZE,
        width,
        height,
      };
      this.worker_.postMessage(resizeMessage);
    }
  };

  private watchDevicePixelRatio_(): void {
    const mediaQuery = globalThis.matchMedia(`(resolution: ${getDevicePixelRatio().toString()}dppx)`);
    mediaQuery.addEventListener("change", this.handleDpiChange_, { once: true });
  }
}
