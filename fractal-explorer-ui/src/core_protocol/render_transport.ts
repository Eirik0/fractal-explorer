import { type ClientMessage } from "./protocol_api.ts";
import { type IndicatorSettings, type OverlayResize } from "./transport_api.ts";

export interface RenderTransport {
  sendClientMessage(payload: ClientMessage): void;
  sendOverlayResize(resize: OverlayResize): void;
  sendIndicatorSettings(indicators: IndicatorSettings): void;
}

export function nextClientSeq(previousSeq: number): number {
  const next = (previousSeq + 1) >>> 0;
  return next === 0 ? 1 : next;
}
