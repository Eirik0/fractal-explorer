import { type ClientMessage } from "./protocol_api.ts";
import { type IndicatorSettings, type OverlayResize } from "./transport_api.ts";

export interface RenderTransport {
  sendClientMessage(payload: ClientMessage): void;
  sendOverlayResize(resize: OverlayResize): void;
  sendIndicatorSettings(indicators: IndicatorSettings): void;
}
