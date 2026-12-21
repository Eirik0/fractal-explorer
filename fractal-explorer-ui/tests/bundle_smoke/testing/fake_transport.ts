import { type WorkerMessage } from "../../../src/core_worker/worker_api.ts";

export type Listener = (event: unknown) => void;

const WEB_SOCKET_OPEN = 1;
const WEB_SOCKET_CLOSED = 3;

export class FakeWorker {
  public readonly postedMessages: WorkerMessage[] = [];
  readonly #listeners = new Map<string, WorkerListenerEntry[]>();

  public addEventListener(
    type: string,
    listener: Listener,
    options?: { readonly once?: boolean },
  ): void {
    const list = this.#listeners.get(type) ?? [];
    list.push({ listener, once: options?.once === true });
    this.#listeners.set(type, list);
  }

  public postMessage(message: WorkerMessage): void {
    this.postedMessages.push(message);
  }

  public emitMessage(data: unknown): void {
    const list = this.#listeners.get("message") ?? [];
    const remaining: WorkerListenerEntry[] = [];
    for (const entry of list) {
      if (!entry.once) remaining.push(entry);
    }
    this.#listeners.set("message", remaining);
    for (const entry of list) {
      entry.listener({ data });
    }
  }
}

export class FakeWebSocket {
  public readonly url: string;
  public readonly sentPayloads: string[] = [];
  public readonly sentBinaryPayloads: ArrayBuffer[] = [];
  readonly #listeners = new Map<string, Listener[]>();
  public binaryType = "";
  public readyState: number = WEB_SOCKET_OPEN;

  constructor(url: string) {
    this.url = url;
  }

  public addEventListener(type: string, listener: Listener): void {
    const list = this.#listeners.get(type) ?? [];
    list.push(listener);
    this.#listeners.set(type, list);
  }

  public close(): void {
    this.readyState = WEB_SOCKET_CLOSED;
  }

  public send(payload: string | ArrayBuffer): void {
    if (typeof payload === "string") {
      this.sentPayloads.push(payload);
    } else {
      this.sentBinaryPayloads.push(payload);
    }
  }

  public emitMessage(data: unknown): void {
    for (const listener of this.#listeners.get("message") ?? []) {
      listener({ data });
    }
  }

  public emitClose(code: number): void {
    this.readyState = WEB_SOCKET_CLOSED;
    for (const listener of this.#listeners.get("close") ?? []) {
      listener({ code });
    }
  }
}

Object.defineProperty(FakeWebSocket, "OPEN", { value: WEB_SOCKET_OPEN });

interface WorkerListenerEntry {
  readonly listener: Listener;
  readonly once: boolean;
}
