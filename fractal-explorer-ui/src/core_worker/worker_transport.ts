import { type ServerMessage } from "../core_protocol/protocol_api.ts";
import { WORKER_RENDER_STATUS, type WorkerMessage, type WorkerRenderStatus } from "./worker_api.ts";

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

export function isWorkerRenderStatus(data: unknown): data is WorkerRenderStatus {
  if (typeof data !== "object" || !data) {
    return false;
  }
  return "type" in data && data.type === WORKER_RENDER_STATUS;
}
