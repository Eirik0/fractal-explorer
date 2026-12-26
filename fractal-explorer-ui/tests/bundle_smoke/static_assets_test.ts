// cSpell:words tEXt
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { describe, it } from "node:test";

import {
  MANDELBROT_MAP_CENTER_X,
  MANDELBROT_MAP_CENTER_Y,
  MANDELBROT_MAP_SPAN,
} from "../../src/core_dom/settings/julia_map/julia_map_math.ts";
import {
  ASSETS_DIR_URL,
  DIST_DIR_URL,
  WEB_ASSETS_DIR_URL,
  WEB_DIST_DIR_URL,
  findBuiltAssetUrl,
} from "./testing/bundle_assets.ts";

const MAP_GENERATOR_URL = new URL(
  "../../../crates/fractal_state/examples/generate_mandelbrot_map/main.rs",
  import.meta.url,
);

function buildExpectedMapFramingChunk(): Uint8Array {
  const payload = Buffer.from(
    `fractal-map-view\0${MANDELBROT_MAP_CENTER_X.toString()},${MANDELBROT_MAP_CENTER_Y.toString()},${MANDELBROT_MAP_SPAN.toString()}`,
    "ascii",
  );
  const header = Buffer.alloc(8);
  header.writeUInt32BE(payload.length, 0);
  header.write("tEXt", 4, "ascii");
  return Buffer.concat([header, payload]);
}

function readRustConstant(source: string, name: string): number {
  const match = new RegExp(`^const\\s+${name}:\\s*f64\\s*=\\s*([^;]+);$`, "mu").exec(source);
  assert.ok(match?.[1], `Missing Rust constant ${name} in generate_mandelbrot_map/main.rs`);
  return Number(match[1].replaceAll("_", ""));
}

function assertMandelbrotMapFramingParity(assetsDirUrl: URL): void {
  const pngFile = readdirSync(assetsDirUrl).find(
    name => name.startsWith("mandelbrot_map-") && name.endsWith(".png"),
  );
  assert.ok(pngFile);
  const pngBytes = readFileSync(new URL(pngFile, assetsDirUrl));
  assert.ok(pngBytes.includes(buildExpectedMapFramingChunk()));
}

function assertStrictIndexHtml(html: string, assetsDirUrl: URL): void {
  assert.match(html, /viewport-fit=cover/);
  assert.match(html, /interactive-widget=resizes-visual/);
  assert.match(html, /name="theme-color"/);
  assert.equal(/<style\b/i.test(html), false);
  assert.equal(/\sstyle\s*=/i.test(html), false);
  assert.equal(html.includes("data:"), false);
  const iconLinks = [...html.matchAll(/<link\b[^>]*\brel="icon"[^>]*>/gu)];
  assert.equal(iconLinks.length, 1);
  const hrefMatch = iconLinks[0]?.[0].match(/href="\.\/assets\/(favicon-[^"]+\.svg)"/u);
  assert.ok(hrefMatch?.[1]);
  assert.ok(readdirSync(assetsDirUrl).includes(hrefMatch[1]));
}

void describe("Oxc production bundle static assets", () => {
  void it("preserves mobile viewport metadata, mobile input font-size rule, and strips assert calls", () => {
    const indexHtml = readFileSync(new URL("index.html", DIST_DIR_URL), "utf8");
    assertStrictIndexHtml(indexHtml, ASSETS_DIR_URL);

    const cssText = readFileSync(findBuiltAssetUrl("index-", ".css"), "utf8");
    assert.match(cssText, /100dvh/);
    assert.match(cssText, /overscroll-behavior:\s*none/);
    assert.match(cssText, /safe-area-inset-top/);
    assert.match(cssText, /pointer:\s*coarse/);
    assert.match(cssText, /--thumb-size:\s*24px/);
    assert.match(cssText, /font-size:\s*16px/);
    assert.match(cssText, /color-scheme:\s*dark/);
    assert.match(cssText, /--z-hud:\s*10/);
    assert.match(cssText, /prefers-reduced-transparency:\s*reduce/);
    assert.match(cssText, /forced-colors:\s*active/);
    assert.match(cssText, /forced-color-adjust:\s*none/);
    assert.equal(cssText.includes("!important"), false);

    assertMandelbrotMapFramingParity(ASSETS_DIR_URL);
    const generatorSource = readFileSync(MAP_GENERATOR_URL, "utf8");
    assert.equal(readRustConstant(generatorSource, "MAP_CENTER_X"), MANDELBROT_MAP_CENTER_X);
    assert.equal(readRustConstant(generatorSource, "MAP_CENTER_Y"), MANDELBROT_MAP_CENTER_Y);
    assert.equal(readRustConstant(generatorSource, "MAP_SPAN"), MANDELBROT_MAP_SPAN);

    const mainJs = readFileSync(findBuiltAssetUrl("index-", ".js"), "utf8");
    const workerJs = readFileSync(findBuiltAssetUrl("client-", ".js"), "utf8");
    assert.equal(mainJs.includes("Required canvas elements not found"), false);
    assert.equal(workerJs.includes("OVERLAY_RESIZE called before initialization"), false);
    assert.match(mainJs, /#[A-Za-z_$]/u);
    assert.match(workerJs, /#[A-Za-z_$]/u);
    assert.equal(mainJs.includes("#reconcileSwatches"), false);
    assert.equal(mainJs.includes("#watchDevicePixelRatio"), false);
    assert.equal(workerJs.includes("#renderFrame"), false);
    assert.equal(workerJs.includes("#handleWorkerMessage"), false);
    assert.equal(workerJs.includes("#splitBatches"), false);
    assert.equal(workerJs.includes("#completionBatches"), false);
    assert.equal(workerJs.trimEnd().includes("\n"), false);
  });

  void it("emits root ./sw.js, relative assets, zero blob URLs, and Oxc-minified workers for src/web", () => {
    const webHtml = readFileSync(new URL("index.html", WEB_DIST_DIR_URL), "utf8");
    assertStrictIndexHtml(webHtml, WEB_ASSETS_DIR_URL);
    assert.match(webHtml, /href="\.\/assets\/main-[^"]+\.css"/);
    assert.match(webHtml, /src="\.\/assets\/main-[^"]+\.js"/);

    const serviceWorkerJs = readFileSync(new URL("sw.js", WEB_DIST_DIR_URL), "utf8");
    assert.match(serviceWorkerJs, /Cross-Origin-Opener-Policy/);
    assert.match(serviceWorkerJs, /Cross-Origin-Embedder-Policy/);
    assert.match(serviceWorkerJs, /Cross-Origin-Resource-Policy/);
    assert.match(serviceWorkerJs, /only-if-cached/);
    assert.equal(serviceWorkerJs.includes("blob:"), false);

    assertMandelbrotMapFramingParity(WEB_ASSETS_DIR_URL);
    const webAssets = readdirSync(WEB_ASSETS_DIR_URL);
    const mainFile = webAssets.find(name => name.startsWith("main-") && name.endsWith(".js"));
    const presenterFile = webAssets.find(
      name => name.startsWith("presenter-") && name.endsWith(".js"),
    );
    const coordinatorFile = webAssets.find(
      name => name.startsWith("coordinator-") && name.endsWith(".js"),
    );
    const computeFile = webAssets.find(name => name.startsWith("compute-") && name.endsWith(".js"));
    assert.ok(mainFile && presenterFile && coordinatorFile && computeFile);

    const webMainJs = readFileSync(new URL(mainFile, WEB_ASSETS_DIR_URL), "utf8");
    const presenterJs = readFileSync(new URL(presenterFile, WEB_ASSETS_DIR_URL), "utf8");
    assert.equal(webMainJs.includes("Required canvas elements not found"), false);
    assert.equal(webMainJs.includes("blob:"), false);
    assert.equal(webMainJs.includes(".terminate("), false);
    assert.equal(presenterJs.includes("Wasm initRuntime failed"), false);
    assert.equal(presenterJs.includes("#consumeSharedFrameSlot"), false);
    assert.match(presenterJs, /#[A-Za-z_$]/u);
    assert.equal(presenterJs.trimEnd().includes("\n"), false);
  });
});
