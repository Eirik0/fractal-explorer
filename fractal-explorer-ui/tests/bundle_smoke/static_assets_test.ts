// cSpell:words ihdr tEXt
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { describe, it } from "node:test";

import {
  PRESET_THUMBNAIL_HEIGHT,
  PRESET_THUMBNAIL_WIDTH,
} from "../../src/core_dom/hud/preset_gallery_dom.ts";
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
  "../../../crates/fractal_state/examples/generate_assets/main.rs",
  import.meta.url,
);
const RUST_PRESETS_URL = new URL("../../../crates/fractal_state/src/presets.rs", import.meta.url);
const PRESETS_SOURCE_ROOT_URL = new URL("../../src/core_dom/hud/presets/", import.meta.url);
const MANDELBROT_MAP_DIMENSION = 240;
const PNG_SIGNATURE = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

interface RustPresetRef {
  readonly id: string;
  readonly family: "mandelbrot" | "julia";
}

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
  assert.ok(match?.[1], `Missing Rust constant ${name} in generate_assets/main.rs`);
  return Number(match[1].replaceAll("_", ""));
}

const FAMILY_BY_RUST_VARIANT = new Map<string, "mandelbrot" | "julia">([
  ["Mandelbrot", "mandelbrot"],
  ["Julia", "julia"],
]);

function readRustPresetRefs(source: string): readonly RustPresetRef[] {
  const startMarker = "pub const PRESETS: &[Preset] = &[";
  const startIndex = source.indexOf(startMarker);
  assert.ok(startIndex >= 0, "Missing PRESETS catalog in crates/fractal_state/src/presets.rs");
  const endIndex = source.indexOf("\n];", startIndex);
  assert.ok(endIndex > startIndex, "Missing closing '];' for PRESETS catalog");
  const catalogSlice = source.slice(startIndex + startMarker.length, endIndex);

  const literalCount = [...catalogSlice.matchAll(/\bPreset\s*\{/gu)].length;
  const entries: RustPresetRef[] = [];
  for (const rawBlock of catalogSlice.split(/\bPreset\s*\{/u).slice(1)) {
    const idMatch = /\bid:\s*"([a-z][a-z0-9_]*)"/u.exec(rawBlock);
    const fractalMatch = /\bfractal:\s*Fractal::([A-Za-z0-9_]+)/u.exec(rawBlock);
    assert.ok(
      idMatch?.[1] && fractalMatch?.[1],
      `Failed to parse Preset entry in presets.rs: ${rawBlock}`,
    );
    const family = FAMILY_BY_RUST_VARIANT.get(fractalMatch[1]);
    assert.ok(family, `Unmapped Fractal variant '${fractalMatch[1]}' in static_assets_test.ts`);
    entries.push({ id: idMatch[1], family });
  }
  assert.equal(
    entries.length,
    literalCount,
    "Parsed preset count must match Preset literal count inside PRESETS",
  );
  assert.ok(
    entries.length >= 2,
    "Expected at least 2 presets in crates/fractal_state/src/presets.rs",
  );
  return entries;
}

function assertRgbPngIhdr(
  pngBytes: Buffer,
  expectedWidth: number,
  expectedHeight: number,
  label: string,
): void {
  assert.ok(pngBytes.length >= 33, `${label}: PNG shorter than minimal signature + IHDR`);
  assert.equal(
    pngBytes.subarray(0, 8).equals(PNG_SIGNATURE),
    true,
    `${label}: invalid PNG signature`,
  );
  assert.equal(pngBytes.readUInt32BE(8), 13, `${label}: unexpected IHDR length`);
  assert.equal(
    pngBytes.subarray(12, 16).toString("ascii"),
    "IHDR",
    `${label}: first chunk must be IHDR`,
  );
  assert.equal(pngBytes.readUInt32BE(16), expectedWidth, `${label}: unexpected PNG width`);
  assert.equal(pngBytes.readUInt32BE(20), expectedHeight, `${label}: unexpected PNG height`);
  assert.equal(pngBytes[24], 8, `${label}: expected 8-bit PNG depth`);
  assert.equal(pngBytes[25], 2, `${label}: expected 8-bit RGB PNG color type`);
}

function assertSourcePresetThumbnailParity(presets: readonly RustPresetRef[]): void {
  const expectedByFamily = new Map<"mandelbrot" | "julia", Set<string>>([
    ["mandelbrot", new Set<string>()],
    ["julia", new Set<string>()],
  ]);
  for (const preset of presets) {
    expectedByFamily.get(preset.family)?.add(`${preset.id}.png`);
  }

  const rootEntries = readdirSync(PRESETS_SOURCE_ROOT_URL).toSorted();
  assert.deepEqual(rootEntries, ["julia", "mandelbrot"]);

  for (const family of ["mandelbrot", "julia"] as const) {
    const folderUrl = new URL(`${family}/`, PRESETS_SOURCE_ROOT_URL);
    const actualFiles = readdirSync(folderUrl).toSorted();
    const expectedFiles = [...(expectedByFamily.get(family) ?? [])].toSorted();
    assert.deepEqual(
      actualFiles,
      expectedFiles,
      `Preset thumbnail mismatch in presets/${family}/ (expected 1-to-1 parity with Rust PRESETS)`,
    );
    for (const filename of actualFiles) {
      const bytes = readFileSync(new URL(filename, folderUrl));
      assertRgbPngIhdr(
        bytes,
        PRESET_THUMBNAIL_WIDTH,
        PRESET_THUMBNAIL_HEIGHT,
        `presets/${family}/${filename}`,
      );
    }
  }
}

function assertEmittedPngParity(assetsDirUrl: URL, presets: readonly RustPresetRef[]): void {
  const emittedPngFiles = readdirSync(assetsDirUrl)
    .filter(name => name.endsWith(".png"))
    .toSorted();
  const expectedStems = ["mandelbrot_map", ...presets.map(preset => preset.id)].toSorted();
  const actualStems = emittedPngFiles.map(filename => {
    const match = /^([a-z0-9_]+)-[A-Za-z0-9_-]+\.png$/u.exec(filename);
    assert.ok(match?.[1], `Unexpected emitted PNG asset name "${filename}"`);
    return match[1];
  });
  assert.deepEqual(
    actualStems.toSorted(),
    expectedStems,
    `Emitted PNG assets in ${assetsDirUrl.pathname} must match mandelbrot_map + Rust PRESETS 1-to-1`,
  );

  for (const filename of emittedPngFiles) {
    const bytes = readFileSync(new URL(filename, assetsDirUrl));
    if (filename.startsWith("mandelbrot_map-")) {
      assertRgbPngIhdr(bytes, MANDELBROT_MAP_DIMENSION, MANDELBROT_MAP_DIMENSION, filename);
      assert.ok(
        bytes.includes(buildExpectedMapFramingChunk()),
        `${filename}: missing framing chunk`,
      );
    } else {
      assertRgbPngIhdr(bytes, PRESET_THUMBNAIL_WIDTH, PRESET_THUMBNAIL_HEIGHT, filename);
    }
  }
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
  void it("preserves mobile viewport metadata, mobile input font-size rule, preset PNG parity, and strips assert calls", () => {
    const rustPresets = readRustPresetRefs(readFileSync(RUST_PRESETS_URL, "utf8"));
    assertSourcePresetThumbnailParity(rustPresets);

    const indexHtml = readFileSync(new URL("index.html", DIST_DIR_URL), "utf8");
    assertStrictIndexHtml(indexHtml, ASSETS_DIR_URL);
    assert.match(indexHtml, /role="tablist"/);
    assert.match(indexHtml, /role="tabpanel"/);

    const cssText = readFileSync(findBuiltAssetUrl("index-", ".css"), "utf8");
    assert.match(cssText, /100dvh/);
    assert.match(cssText, /overscroll-behavior:\s*none/);
    assert.match(cssText, /safe-area-inset-top/);
    assert.match(cssText, /pointer:\s*coarse/);
    assert.match(cssText, /--thumb-size:\s*24px/);
    assert.match(cssText, /min-height:\s*44px/);
    assert.match(cssText, /(?:max-width:\s*640px|width\s*<=\s*640px)/);
    assert.match(cssText, /45dvh/);
    assert.match(cssText, /hud-panel-open/);
    assert.match(cssText, /font-size:\s*16px/);
    assert.match(cssText, /color-scheme:\s*dark/);
    assert.match(cssText, /--color-bg-opacity:\s*50%/);
    assert.match(cssText, /--panel-blur:\s*4px/);
    assert.match(cssText, /--panel-text-shadow-opacity:\s*80%/);
    assert.match(cssText, /--panel-border-opacity:\s*20%/);
    assert.match(cssText, /--color-active-bg:/);
    assert.match(cssText, /--z-hud:\s*10/);
    assert.match(cssText, /prefers-reduced-transparency:\s*reduce/);
    assert.match(cssText, /forced-colors:\s*active/);
    assert.match(cssText, /forced-color-adjust:\s*none/);
    assert.equal(cssText.includes("resize:"), false);
    assert.equal(cssText.includes("!important"), false);

    assertEmittedPngParity(ASSETS_DIR_URL, rustPresets);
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
    assert.equal(mainJs.trimEnd().includes("\n"), false);
    assert.equal(workerJs.trimEnd().includes("\n"), false);
  });

  void it("emits root ./sw.js, relative assets, preset PNG parity, zero blob URLs, and Oxc-minified workers for src/web", () => {
    const rustPresets = readRustPresetRefs(readFileSync(RUST_PRESETS_URL, "utf8"));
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

    assertEmittedPngParity(WEB_ASSETS_DIR_URL, rustPresets);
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
