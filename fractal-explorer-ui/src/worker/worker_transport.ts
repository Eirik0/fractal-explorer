import { type ClientMessage, type ServerMessage } from "../protocol_api.ts";
import { WORKER_CLIENT_MESSAGE, type WorkerMessage } from "./worker_api.ts";

export function postClientMessage(
  target: Pick<MessagePort, "postMessage">,
  payload: ClientMessage,
): void {
  const message: WorkerMessage = {
    type: WORKER_CLIENT_MESSAGE,
    payload,
  };
  target.postMessage(message);
}

export function parseServerMessage(raw: string): ServerMessage {
  const parsed: unknown = JSON.parse(raw);
  return parsed as ServerMessage;
}

export function readServerMessage(event: MessageEvent<unknown>): ServerMessage {
  return event.data as ServerMessage;
}

export function readWorkerMessage(event: MessageEvent<unknown>): WorkerMessage {
  return event.data as WorkerMessage;
}
