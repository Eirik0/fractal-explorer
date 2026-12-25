import { type ClientMessage } from "../core_protocol/protocol_api.ts";
import { type RenderTransport, nextClientSeq } from "../core_protocol/render_transport.ts";
import { type IndicatorSettings, type OverlayResize } from "../core_protocol/transport_api.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_OVERLAY_RESIZE,
  type WorkerMessage,
} from "./worker_api.ts";

export interface WorkerMessageTarget {
  postMessage(message: WorkerMessage): void;
}

export function createWorkerRenderTransport(target: WorkerMessageTarget): RenderTransport {
  let currentSeq = 0;
  return {
    sendClientMessage: (payload: ClientMessage): void => {
      currentSeq = nextClientSeq(currentSeq);
      const message: WorkerMessage = {
        type: WORKER_CLIENT_MESSAGE,
        payload: { seq: currentSeq, command: payload },
      };
      target.postMessage(message);
    },
    sendOverlayResize: (resize: OverlayResize): void => {
      const message: WorkerMessage = {
        type: WORKER_OVERLAY_RESIZE,
        width: resize.width,
        height: resize.height,
        pixelRatio: resize.pixelRatio,
      };
      target.postMessage(message);
    },
    sendIndicatorSettings: (indicators: IndicatorSettings): void => {
      const message: WorkerMessage = {
        type: WORKER_INDICATOR_SETTINGS,
        highContrast: indicators.highContrast,
        renderIndicator: indicators.renderIndicator,
        cursorTrails: indicators.cursorTrails,
        activeRegions: indicators.activeRegions,
        splitIndicator: indicators.splitIndicator,
        completionIndicator: indicators.completionIndicator,
        colorMode: indicators.colorMode,
        fadeDurationMs: indicators.fadeDurationMs,
      };
      target.postMessage(message);
    },
  };
}
