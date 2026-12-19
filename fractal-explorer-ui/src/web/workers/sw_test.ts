import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { SW_COI_HEADERS, handleServiceWorkerFetch } from "./sw.ts";

void describe("sw.ts cross-origin isolation fetch handler", () => {
  void it("attaches Safari-compatible COOP, COEP, and CORP headers to same-origin responses", async () => {
    const request = new Request("https://example.github.io/fractal-explorer/index.html");
    const promise = handleServiceWorkerFetch(request, "https://example.github.io", () =>
      Promise.resolve(
        new Response("<!doctype html>", {
          status: 200,
          headers: { "Content-Type": "text/html" },
        }),
      ),
    );
    assert.ok(promise);
    const response = await promise;
    assert.equal(response.status, 200);
    assert.equal(response.headers.get("Content-Type"), "text/html");
    for (const [name, value] of SW_COI_HEADERS) {
      assert.equal(response.headers.get(name), value);
    }
  });

  void it("skips Chromium DevTools only-if-cached non-same-origin requests", () => {
    const fakeRequest = {
      url: "https://example.github.io/fractal-explorer/",
      cache: "only-if-cached",
      mode: "navigate",
    } as unknown as Request;
    const result = handleServiceWorkerFetch(fakeRequest, "https://example.github.io", () =>
      Promise.reject(new Error("should not fetch")),
    );
    assert.equal(result, undefined);
  });

  void it("passes through cross-origin requests untouched", () => {
    const request = new Request("https://other.example/resource.png");
    const result = handleServiceWorkerFetch(request, "https://example.github.io", () =>
      Promise.reject(new Error("should not fetch")),
    );
    assert.equal(result, undefined);
  });

  void it("preserves opaque status-0 responses without throwing", async () => {
    const opaqueResponse = {
      status: 0,
      statusText: "",
      type: "opaque",
      headers: new Headers(),
      body: undefined,
    } as unknown as Response;
    const request = new Request("https://example.github.io/opaque");
    const promise = handleServiceWorkerFetch(request, "https://example.github.io", () =>
      Promise.resolve(opaqueResponse),
    );
    assert.ok(promise);
    assert.equal(await promise, opaqueResponse);
  });

  void it("handles null-body 304 responses without throwing on Response construction", async () => {
    const request = new Request("https://example.github.io/fractal-explorer/index.html");
    const fake304 = {
      status: 304,
      statusText: "Not Modified",
      type: "basic",
      headers: new Headers([["ETag", '"abc"']]),
      body: new ReadableStream(),
    } as unknown as Response;
    const promise = handleServiceWorkerFetch(request, "https://example.github.io", () =>
      Promise.resolve(fake304),
    );
    assert.ok(promise);
    const response = await promise;
    assert.equal(response.status, 304);
    assert.equal(response.headers.get("Cross-Origin-Opener-Policy"), "same-origin");
    assert.equal(response.headers.get("Cross-Origin-Embedder-Policy"), "require-corp");
  });
});
