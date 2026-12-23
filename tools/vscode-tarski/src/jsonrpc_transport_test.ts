import * as assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { PassThrough } from "node:stream";
import { test } from "node:test";

import { JsonRpcStreamTransport } from "./jsonrpc_transport.ts";

function frameJson(payload: unknown, lfOnly: boolean = false): Buffer {
  const body = Buffer.from(JSON.stringify(payload), "utf8");
  const separator = lfOnly ? "\n" : "\r\n";
  const header = Buffer.from(
    `Content-Length: ${String(body.byteLength)}${separator}${separator}`,
    "ascii",
  );
  return Buffer.concat([header, body]);
}

void test("handles fragmented multi-byte frames, notifications, request correlation, and clean shutdown", async () => {
  const serverToClient = new PassThrough();
  const clientToServer = new PassThrough();
  const notifications: Array<{ readonly method: string; readonly params: unknown }> = [];
  const traces: string[] = [];

  const transport = new JsonRpcStreamTransport({
    input: serverToClient,
    output: clientToServer,
    onNotification: (method, params) => {
      notifications.push({ method, params });
    },
    onTrace: line => {
      traces.push(line);
    },
    timeoutMs: 2_000,
  });

  const outboundChunks: Buffer[] = [];
  clientToServer.on("data", (chunk: Buffer) => {
    outboundChunks.push(chunk);
  });

  const requestPromise = transport.sendRequest("initialize", { note: "🚀é" });
  transport.sendNotification("initialized", {});

  const combined = Buffer.concat([
    frameJson({
      jsonrpc: "2.0",
      method: "textDocument/publishDiagnostics",
      params: { uri: "file:///a.rs", diagnostics: [] },
    }),
    frameJson({ jsonrpc: "2.0", id: 1, result: { capabilities: { ok: "🚀" } } }, true),
  ]);

  // Feed 7 bytes at a time to exercise arbitrary UTF-8 and header boundary fragmentation.
  for (let offset = 0; offset < combined.byteLength; offset += 7) {
    serverToClient.write(combined.subarray(offset, offset + 7));
  }

  const initResult = await requestPromise;
  assert.deepEqual(initResult, { capabilities: { ok: "🚀" } });
  assert.equal(notifications.length, 1);
  assert.equal(notifications[0]?.method, "textDocument/publishDiagnostics");
  assert.ok(traces.length >= 3);
  assert.ok(Buffer.concat(outboundChunks).toString("utf8").includes('"initialize"'));

  const shutdownPromise = transport.shutdownAndClose();
  serverToClient.write(frameJson({ jsonrpc: "2.0", id: 2, result: {} }));
  await shutdownPromise;
  assert.equal(transport.isClosed(), true);
});

void test("rejects pending requests on server error response or malformed header", async () => {
  const serverToClient = new PassThrough();
  const clientToServer = new PassThrough();
  const transport = new JsonRpcStreamTransport({
    input: serverToClient,
    output: clientToServer,
    onNotification: () => {},
    timeoutMs: 2_000,
  });

  const failingRequest = transport.sendRequest("unknown/method");
  serverToClient.write(
    frameJson({
      jsonrpc: "2.0",
      id: 1,
      error: { code: -32601, message: "method not found" },
    }),
  );
  await assert.rejects(failingRequest, /method not found/u);

  const abortedRequest = transport.sendRequest("textDocument/documentLink");
  serverToClient.write(Buffer.from("Malformed-Header-Without-Colon\r\n\r\n{}", "ascii"));
  await assert.rejects(abortedRequest, /Malformed/u);
  assert.equal(transport.isClosed(), true);
});
