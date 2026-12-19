import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { type UserConfig } from "vite";

import { CROSS_ORIGIN_ISOLATION_HEADERS, createUiViteConfig } from "./vite_config.ts";

type RolldownConfig = NonNullable<NonNullable<UserConfig["build"]>["rolldownOptions"]>;

function assertOxcAssertPure(rolldown: RolldownConfig | undefined): void {
  assert.ok(rolldown);
  const { treeshake, output } = rolldown;
  assert.ok(typeof treeshake === "object");
  assert.deepEqual(treeshake.manualPureFunctions, ["assert"]);
  assert.ok(output && !Array.isArray(output));
  const { minify } = output;
  assert.ok(typeof minify === "object");
  assert.ok(typeof minify.compress === "object");
  assert.deepEqual(minify.compress.treeshake?.manualPureFunctions, ["assert"]);
}

void describe("createUiViteConfig", () => {
  void it("configures Oxc minification with assert marked pure for main and worker bundles", () => {
    const config = createUiViteConfig({ outDir: "../../../target/ui-dist" });
    assert.equal(config.base, "./");
    assert.ok(config.build);
    assert.equal(config.build.outDir, "../../../target/ui-dist");
    assert.equal(config.build.minify, "oxc");
    assert.equal(config.worker?.format, "es");
    assert.deepEqual(config.server?.headers, CROSS_ORIGIN_ISOLATION_HEADERS);
    assert.deepEqual(config.preview?.headers, CROSS_ORIGIN_ISOLATION_HEADERS);

    assertOxcAssertPure(config.build.rolldownOptions);
    assertOxcAssertPure(config.worker.rolldownOptions);
  });

  void it("forwards optional dev server proxy, plugins, and publicDir settings", () => {
    const config = createUiViteConfig({
      outDir: "../../../target/web-dist",
      publicDir: false,
      plugins: [],
      server: {
        proxy: {
          "/ws": {
            target: "ws://127.0.0.1:3000",
            ws: true,
          },
        },
      },
    });
    assert.ok(config.server?.proxy?.["/ws"]);
    assert.deepEqual(config.server.headers, CROSS_ORIGIN_ISOLATION_HEADERS);
    assert.deepEqual(config.preview?.headers, CROSS_ORIGIN_ISOLATION_HEADERS);
    assert.equal(config.publicDir, false);
    assert.deepEqual(config.plugins, []);

    const noCoi = createUiViteConfig({
      outDir: "../../../target/web-dist",
      crossOriginIsolation: false,
    });
    assert.deepEqual(noCoi.server?.headers, {});
    assert.deepEqual(noCoi.preview?.headers, {});
  });
});
