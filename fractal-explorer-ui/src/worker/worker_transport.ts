import { type ClientMessage, type ServerMessage } from "../protocol_api.ts";
import { WORKER_CLIENT_MESSAGE, type WorkerMessage } from "./worker_api.ts";

export interface WorkerMessageTarget {
  postMessage(message: WorkerMessage): void;
}

export function postClientMessage(target: WorkerMessageTarget, payload: ClientMessage): void {
  const message: WorkerMessage = {
    type: WORKER_CLIENT_MESSAGE,
    payload,
  };
  target.postMessage(message);
}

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
  // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- Main thread posts typed WorkerMessage payloads via postClientMessage and typed envelopes
  return event.data as WorkerMessage;
}
