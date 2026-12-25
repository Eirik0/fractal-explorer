import { type ServerMessage } from "../core_protocol/protocol_api.ts";
import {
  WORKER_RENDER_ACTIVITY,
  type WorkerMessage,
  type WorkerRenderActivity,
} from "./worker_api.ts";

export function parseServerMessage(raw: string): ServerMessage {
  const parsed: unknown = JSON.parse(raw);
  // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- Rust server serializes verified ServerMessage DTOs over authenticated WebSocket
  return parsed as ServerMessage;
}

export function readServerMessage(event: MessageEvent<unknown>): ServerMessage {
  // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- Dedicated worker forwards verified ServerMessage objects to main thread
  return event.data as ServerMessage;
}

export function readWorkerMessage(event: MessageEvent<unknown>): WorkerMessage {
  // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- Main thread posts typed WorkerMessage payloads via createWorkerRenderTransport and typed envelopes
  return event.data as WorkerMessage;
}

export function parseWorkerRenderActivity(data: unknown): WorkerRenderActivity | undefined {
  if (typeof data !== "object" || !data || !("type" in data)) {
    return undefined;
  }
  if (data.type !== WORKER_RENDER_ACTIVITY || !("active" in data)) {
    return undefined;
  }
  return typeof data.active === "boolean"
    ? { type: WORKER_RENDER_ACTIVITY, active: data.active }
    : undefined;
}
