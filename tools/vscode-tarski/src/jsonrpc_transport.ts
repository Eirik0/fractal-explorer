/** Zero-dependency `Content-Length` JSON-RPC 2.0 byte-stream client over Node `Readable`/`Writable`. */

import { Buffer } from "node:buffer";
import { type Readable, type Writable } from "node:stream";

import { asRecord } from "./lsp_codec.ts";
import {
  DEFAULT_RPC_TIMEOUT_MS,
  MAX_LSP_FRAME_BYTES,
  type JsonRpcNotificationMessage,
  type JsonRpcOutgoingMessage,
  type JsonRpcRequestMessage,
} from "./lsp_protocol_api.ts";

export interface JsonRpcTransportOptions {
  readonly input: Readable;
  readonly output: Writable;
  readonly onNotification: (method: string, params: unknown) => void;
  readonly onTrace?: (line: string) => void;
  readonly timeoutMs?: number;
}

interface PendingRpcCall {
  readonly timer: NodeJS.Timeout;
  readonly resolve: (value: unknown) => void;
  readonly reject: (reason: Error) => void;
}

interface HeaderDelimiter {
  readonly index: number;
  readonly length: number;
}

interface ParsedFrameHeader {
  readonly bodyOffset: number;
  readonly contentLength: number;
}

export class JsonRpcStreamTransport {
  readonly #input: Readable;
  readonly #output: Writable;
  readonly #onNotification: (method: string, params: unknown) => void;
  readonly #onTrace: ((line: string) => void) | undefined;
  readonly #pending: Map<number, PendingRpcCall> = new Map<number, PendingRpcCall>();
  readonly #timeoutMs: number;
  #buffer: Buffer = Buffer.alloc(0);
  #closed: boolean = false;
  #closeReason: string = "LSP transport closed";
  #nextId: number = 1;

  constructor(options: JsonRpcTransportOptions) {
    this.#input = options.input;
    this.#output = options.output;
    this.#onNotification = options.onNotification;
    this.#onTrace = options.onTrace;
    this.#timeoutMs = options.timeoutMs ?? DEFAULT_RPC_TIMEOUT_MS;

    this.#input.on("data", (chunk: Buffer | string) => {
      this.#onChunk(chunk);
    });
    this.#input.on("end", () => {
      this.close("LSP stdout stream ended");
    });
    this.#input.on("error", (error: Error) => {
      this.close(`LSP stdout error: ${error.message}`);
    });
    this.#output.on("error", (error: Error) => {
      this.close(`LSP stdin error: ${error.message}`);
    });
  }

  public isClosed(): boolean {
    return this.#closed;
  }

  public async shutdownAndClose(): Promise<void> {
    if (this.#closed) {
      return;
    }
    try {
      await this.sendRequest("shutdown");
      this.sendNotification("exit");
    } catch {
      // Transport closed or timed out during shutdown.
    } finally {
      this.close("LSP client shutdown");
    }
  }

  public sendRequest(method: string, params?: unknown): Promise<unknown> {
    if (this.#closed) {
      return Promise.reject(
        new Error(`Cannot send '${method}' on closed LSP transport: ${this.#closeReason}`),
      );
    }
    const id = this.#nextId;
    this.#nextId += 1;
    const message: JsonRpcRequestMessage =
      params !== undefined
        ? { jsonrpc: "2.0", id, method, params }
        : { jsonrpc: "2.0", id, method };

    return new Promise<unknown>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.#pending.delete(id);
        reject(new Error(`LSP request '${method}' (id=${String(id)}) timed out`));
      }, this.#timeoutMs);
      this.#pending.set(id, { timer, resolve, reject });
      this.#writeOutgoing(message);
    });
  }

  public sendNotification(method: string, params?: unknown): void {
    if (this.#closed) {
      return;
    }
    const message: JsonRpcNotificationMessage =
      params !== undefined ? { jsonrpc: "2.0", method, params } : { jsonrpc: "2.0", method };
    this.#writeOutgoing(message);
  }

  public close(reason: string = "LSP transport closed"): void {
    if (this.#closed) {
      return;
    }
    this.#closed = true;
    this.#closeReason = reason;
    this.#buffer = Buffer.alloc(0);
    for (const [, entry] of this.#pending) {
      clearTimeout(entry.timer);
      entry.reject(new Error(reason));
    }
    this.#pending.clear();
    this.#output.end();
  }

  #writeOutgoing(message: JsonRpcOutgoingMessage): void {
    const serialized = JSON.stringify(message);
    const bodyBytes = Buffer.from(serialized, "utf8");
    const header = `Content-Length: ${String(bodyBytes.byteLength)}\r\n\r\n`;
    this.#onTrace?.(`-> ${serialized}`);
    this.#output.write(header, "ascii");
    this.#output.write(bodyBytes);
  }

  #onChunk(chunk: Buffer | string): void {
    if (this.#closed) {
      return;
    }
    const incoming = typeof chunk === "string" ? Buffer.from(chunk, "utf8") : chunk;
    if (this.#buffer.byteLength + incoming.byteLength > MAX_LSP_FRAME_BYTES * 2) {
      this.close("LSP frame buffer exceeded safety ceiling");
      return;
    }
    this.#buffer =
      this.#buffer.byteLength === 0 ? incoming : Buffer.concat([this.#buffer, incoming]);
    this.#drainFrames();
  }

  #drainFrames(): void {
    while (!this.#closed && this.#buffer.byteLength > 0) {
      const delimiter = findHeaderDelimiter(this.#buffer);
      if (!delimiter) {
        return;
      }
      const parsed = parseNextFrameHeader(this.#buffer, delimiter);
      if (!parsed) {
        this.close("Malformed or oversized Content-Length header from LSP server");
        return;
      }
      const frameEnd = parsed.bodyOffset + parsed.contentLength;
      if (this.#buffer.byteLength < frameEnd) {
        return;
      }
      const bodySlice = this.#buffer.subarray(parsed.bodyOffset, frameEnd);
      this.#buffer = this.#buffer.subarray(frameEnd);
      const rawJson = bodySlice.toString("utf8");
      this.#onTrace?.(`<- ${rawJson}`);
      try {
        const decoded: unknown = JSON.parse(rawJson);
        this.#dispatchPayload(decoded);
      } catch {
        this.close("Invalid JSON received from LSP server");
        return;
      }
    }
  }

  #dispatchPayload(rawPayload: unknown): void {
    const record = asRecord(rawPayload);
    if (!record) {
      return;
    }
    if (typeof record["id"] === "number" && !("method" in record)) {
      this.#handleResponse(record["id"], record["error"], record["result"]);
      return;
    }
    if (typeof record["method"] === "string") {
      this.#onNotification(record["method"], record["params"]);
    }
  }

  #handleResponse(id: number, errorRaw: unknown, result: unknown): void {
    const pending = this.#pending.get(id);
    if (!pending) {
      return;
    }
    this.#pending.delete(id);
    clearTimeout(pending.timer);

    const errorObject = asRecord(errorRaw);
    if (errorObject) {
      const message =
        typeof errorObject["message"] === "string" ? errorObject["message"] : "LSP error";
      pending.reject(new Error(message));
      return;
    }
    pending.resolve(result);
  }
}

function findHeaderDelimiter(buffer: Buffer): HeaderDelimiter | undefined {
  const crlfIndex = buffer.indexOf("\r\n\r\n");
  const lfIndex = buffer.indexOf("\n\n");
  if (crlfIndex >= 0 && (lfIndex < 0 || crlfIndex < lfIndex)) {
    return { index: crlfIndex, length: 4 };
  }
  if (lfIndex >= 0) {
    return { index: lfIndex, length: 2 };
  }
  return undefined;
}

function parseNextFrameHeader(
  buffer: Buffer,
  delimiter: HeaderDelimiter,
): ParsedFrameHeader | undefined {
  const headerText = buffer.subarray(0, delimiter.index).toString("ascii");
  const contentLength = extractContentLength(headerText);
  if (contentLength === undefined || contentLength > MAX_LSP_FRAME_BYTES) {
    return undefined;
  }
  return {
    bodyOffset: delimiter.index + delimiter.length,
    contentLength,
  };
}

function extractContentLength(headerBlock: string): number | undefined {
  let found: number | undefined = undefined;
  for (const rawLine of headerBlock.split(/\r?\n/u)) {
    const colon = rawLine.indexOf(":");
    if (colon <= 0) {
      return undefined;
    }
    const name = rawLine.slice(0, colon).trim().toLowerCase();
    const value = rawLine.slice(colon + 1).trim();
    if (name === "content-length") {
      if (!/^\d+$/u.test(value)) {
        return undefined;
      }
      const parsed = Number.parseInt(value, 10);
      if (!Number.isSafeInteger(parsed) || parsed < 0) {
        return undefined;
      }
      if (found !== undefined && found !== parsed) {
        return undefined;
      }
      found = parsed;
    }
  }
  return found;
}
