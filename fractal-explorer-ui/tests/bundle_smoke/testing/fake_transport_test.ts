import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { FakeWebSocket, FakeWorker } from "./fake_transport.ts";

void describe("FakeWorker and FakeWebSocket transport shims", () => {
  void it("prunes once-listeners on FakeWorker while retaining persistent listeners", () => {
    const worker = new FakeWorker();
    const received: unknown[] = [];

    worker.addEventListener(
      "message",
      event => {
        received.push(["once", event]);
      },
      { once: true },
    );
    worker.addEventListener("message", event => {
      received.push(["always", event]);
    });

    worker.emitMessage("first");
    worker.emitMessage("second");
    assert.deepEqual(received, [
      ["once", { data: "first" }],
      ["always", { data: "first" }],
      ["always", { data: "second" }],
    ]);
  });

  void it("preserves static OPEN across FakeWebSocket subclasses and separates text vs binary sends", () => {
    class ScopedSocket extends FakeWebSocket {}

    assert.equal(Reflect.get(ScopedSocket, "OPEN"), 1);
    const socket = new ScopedSocket("ws://127.0.0.1:3000/ws");
    const binary = new Uint32Array([7]).buffer;
    socket.send('{"seq":1}');
    socket.send(binary);
    assert.deepEqual(socket.sentPayloads, ['{"seq":1}']);
    assert.deepEqual(socket.sentBinaryPayloads, [binary]);

    socket.emitClose(4000);
    assert.equal(socket.readyState, 3);
  });
});
