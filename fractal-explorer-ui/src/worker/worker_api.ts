import { type ClientMessage } from "../protocol_api.ts";

export const WORKER_INIT = 0;
export const WORKER_OVERLAY_RESIZE = 1;
export const WORKER_INDICATOR_SETTINGS = 2;
export const WORKER_CLIENT_MESSAGE = 3;

export interface WorkerInit {
  readonly type: typeof WORKER_INIT;
  readonly fractalCanvas: OffscreenCanvas;
  readonly overlayCanvas: OffscreenCanvas;
  readonly pixelRatio: number;
}

export interface WorkerOverlayResize {
  readonly type: typeof WORKER_OVERLAY_RESIZE;
  readonly width: number;
  readonly height: number;
  readonly pixelRatio: number;
}

export interface WorkerIndicatorSettings {
  readonly type: typeof WORKER_INDICATOR_SETTINGS;
  readonly renderIndicator: boolean;
  readonly splitIndicator: boolean;
  readonly completionIndicator: boolean;
}

export interface WorkerClientEnvelope {
  readonly type: typeof WORKER_CLIENT_MESSAGE;
  readonly payload: ClientMessage;
}

export type WorkerMessage =
  | WorkerInit
  | WorkerOverlayResize
  | WorkerIndicatorSettings
  | WorkerClientEnvelope;
