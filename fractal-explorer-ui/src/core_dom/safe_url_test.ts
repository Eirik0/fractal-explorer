import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { toSafeUrl } from "./safe_url.ts";

void describe("toSafeUrl", () => {
  void it("allows safe relative, http, https, and module-resolved local URLs", () => {
    assert.equal(toSafeUrl("./assets/mandelbrot_map.png"), "./assets/mandelbrot_map.png");
    assert.equal(toSafeUrl("../mandelbrot_map.png"), "../mandelbrot_map.png");
    assert.equal(toSafeUrl("/assets/mandelbrot_map.png"), "/assets/mandelbrot_map.png");
    assert.equal(
      toSafeUrl("http://127.0.0.1:3000/assets/mandelbrot_map.png"),
      "http://127.0.0.1:3000/assets/mandelbrot_map.png",
    );
    assert.equal(
      toSafeUrl("https://example.com/fractal-explorer/assets/mandelbrot_map.png"),
      "https://example.com/fractal-explorer/assets/mandelbrot_map.png",
    );

    const localAsset = new URL("./settings/julia_map/mandelbrot_map.png", import.meta.url).href;
    assert.equal(toSafeUrl(localAsset), localAsset);
  });

  void it("rejects javascript, data, blob, vbscript, ftp, protocol-relative, control-char, empty, and malformed URLs", () => {
    const blocked = [
      "",
      "   ",
      "//evil.example/map.png",
      "/\\evil.example/map.png",
      "/\t/evil.example/map.png",
      "/\n/evil.example/map.png",
      "/\r\\evil.example/map.png",
      "https://example.com/\u0000map.png",
      "javascript:alert(1)",
      "JAVASCRIPT:alert(1)",
      "data:image/png;base64,AAAA",
      "blob:https://example.com/12345678",
      "vbscript:alert(1)",
      "ftp://example.com/map.png",
      "not a url",
    ];
    for (const candidate of blocked) {
      assert.throws(() => toSafeUrl(candidate), RangeError);
    }
  });
});
