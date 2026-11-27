import { type WorkerMessage } from "./api";
import * as Message from "./message.types";

function getDevicePixelRatio(): number {
  return globalThis.devicePixelRatio > 0 ? globalThis.devicePixelRatio : 1;
}

export function getInitialCanvasSize(): [number, number] {
  const scale = getDevicePixelRatio();
  return [Math.max(1, Math.round(globalThis.innerWidth * scale)), Math.max(1, Math.round(globalThis.innerHeight * scale))];
}

export class Viewport {
  private highDpi_ = true;
  private lastWidth_ = 0;
  private lastHeight_ = 0;

  constructor(private readonly worker_: Worker) {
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
    const scale = this.getScale_();
    const width = Math.round(globalThis.innerWidth * scale);
    const height = Math.round(globalThis.innerHeight * scale);
    if (width <= 0 || height <= 0) return;
    if (width === this.lastWidth_ && height === this.lastHeight_) return;
    this.lastWidth_ = width;
    this.lastHeight_ = height;
    const resizeMessage: WorkerMessage = {
      type: Message.RESIZE,
      width,
      height,
    };
    this.worker_.postMessage(resizeMessage);
  };

  private watchDevicePixelRatio_(): void {
    const mediaQuery = globalThis.matchMedia(`(resolution: ${getDevicePixelRatio().toString()}dppx)`);
    mediaQuery.addEventListener("change", this.handleDpiChange_, { once: true });
  }
}
