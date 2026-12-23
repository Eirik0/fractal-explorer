import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { type IncomingMessage, type ServerResponse } from "node:http";
import { resolve } from "node:path";

import { type Plugin, type UserConfig, type ViteDevServer } from "vite";

import { CROSS_ORIGIN_ISOLATION_HEADERS, createUiViteConfig } from "../../vite_config.ts";

const WEB_DIR = import.meta.dirname;
const UI_ROOT = resolve(WEB_DIR, "../..");
const REPO_ROOT = resolve(UI_ROOT, "..");
const WASM_STAGE_DIR = resolve(REPO_ROOT, "target/wasm-stage");
const THREADED_WASM_NAME = "fractal_wasm_threaded.wasm";
const SINGLE_WASM_NAME = "fractal_wasm_single.wasm";
const HASH_PREFIX_LEN = 8;

interface StagedWasmArtifact {
  readonly sourceName: string;
  readonly emittedFileName: string;
  readonly relativeUrl: string;
  readonly bytes: Buffer;
}

const requireWasm = process.env["FRACTAL_REQUIRE_WASM"] === "1";
const crossOriginIsolation = process.env["PAGE_NO_COI"] !== "1";

const webConfig: UserConfig = createUiViteConfig({
  entryScript: "./src/web/main.ts",
  outDir: "../target/web-dist",
  publicDir: false,
  crossOriginIsolation,
  plugins: [
    createWebBuildPlugin(WASM_STAGE_DIR, requireWasm),
    createWebDevMiddlewarePlugin(WASM_STAGE_DIR, crossOriginIsolation),
  ],
});

export default webConfig;

function createWebBuildPlugin(stageDir: string, requireStaged: boolean): Plugin {
  let staged: readonly StagedWasmArtifact[] = [];

  return {
    name: "fractal-web-build",
    apply: "build",
    config(): UserConfig {
      return {
        build: {
          rolldownOptions: {
            input: {
              main: resolve(UI_ROOT, "index.html"),
              sw: resolve(WEB_DIR, "workers/sw.ts"),
            },
            output: {
              entryFileNames: chunkInfo =>
                chunkInfo.name === "sw" ? "sw.js" : "assets/[name]-[hash].js",
            },
          },
        },
      };
    },
    buildStart(): void {
      staged = loadStagedWasm(stageDir, requireStaged);
    },
    transform(code: string, id: string): string | undefined {
      if (!id.endsWith("web_worker_api.ts") || staged.length === 0) {
        return undefined;
      }
      let next = code;
      for (const item of staged) {
        next = next.replace(`./${item.sourceName}`, item.relativeUrl);
      }
      return next === code ? undefined : next;
    },
    generateBundle(): void {
      for (const item of staged) {
        this.emitFile({
          type: "asset",
          fileName: item.emittedFileName,
          source: item.bytes,
        });
      }
    },
  };
}

function createWebDevMiddlewarePlugin(stageDir: string, coiHeaders: boolean): Plugin {
  return {
    name: "fractal-web-dev",
    apply: "serve",
    configureServer(server): void {
      attachWebDevMiddleware(server, stageDir, coiHeaders);
    },
  };
}

function loadStagedWasm(stageDir: string, requireStaged: boolean): readonly StagedWasmArtifact[] {
  const names = [THREADED_WASM_NAME, SINGLE_WASM_NAME];
  const artifacts: StagedWasmArtifact[] = [];
  for (const sourceName of names) {
    const fullPath = resolve(stageDir, sourceName);
    if (!existsSync(fullPath)) {
      if (requireStaged) {
        throw new Error(
          `Missing staged Wasm artifact '${fullPath}'. Run tools.tasks.build_wasm --stage-dir target/wasm-stage first.`,
        );
      }
      return [];
    }
    const bytes = readFileSync(fullPath);
    const hash = createHash("sha256").update(bytes).digest("hex").slice(0, HASH_PREFIX_LEN);
    const stem = sourceName.replace(/\.wasm$/u, "");
    const emittedFileName = `assets/${stem}-${hash}.wasm`;
    artifacts.push({
      sourceName,
      emittedFileName,
      relativeUrl: `./${emittedFileName}`,
      bytes,
    });
  }
  return artifacts;
}

function attachWebDevMiddleware(
  server: ViteDevServer,
  stageDir: string,
  coiHeaders: boolean,
): void {
  server.middlewares.use((request: IncomingMessage, response: ServerResponse, next) => {
    const urlPath = request.url?.split("?", 1)[0];
    if (urlPath === `/${THREADED_WASM_NAME}` || urlPath === `/${SINGLE_WASM_NAME}`) {
      const filePath = resolve(stageDir, urlPath.slice(1));
      if (existsSync(filePath)) {
        if (coiHeaders) {
          writeCoiHeaders(response);
        }
        response.setHeader("Content-Type", "application/wasm");
        response.end(readFileSync(filePath));
        return;
      }
    }
    next();
  });
}

function writeCoiHeaders(response: ServerResponse): void {
  for (const [headerName, headerValue] of Object.entries(CROSS_ORIGIN_ISOLATION_HEADERS)) {
    response.setHeader(headerName, headerValue);
  }
}
