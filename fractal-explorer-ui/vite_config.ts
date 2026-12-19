import { defineConfig, type UserConfig } from "vite";

export const CROSS_ORIGIN_ISOLATION_HEADERS: Readonly<Record<string, string>> = {
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Embedder-Policy": "require-corp",
  "Cross-Origin-Resource-Policy": "same-origin",
};

const OXC_MINIFY = {
  compress: {
    dropConsole: true,
    dropDebugger: true,
    treeshake: {
      manualPureFunctions: ["assert"],
    },
  },
  mangle: {
    toplevel: true,
  },
};

export interface UiViteConfigOptions {
  readonly outDir: string;
  readonly plugins?: UserConfig["plugins"];
  readonly publicDir?: UserConfig["publicDir"];
  readonly server?: UserConfig["server"];
  readonly crossOriginIsolation?: boolean;
}

export function createUiViteConfig(options: UiViteConfigOptions): UserConfig {
  const coiHeaders = options.crossOriginIsolation === false ? {} : CROSS_ORIGIN_ISOLATION_HEADERS;
  const serverHeaders = {
    ...coiHeaders,
    ...options.server?.headers,
  };

  return defineConfig({
    base: "./",
    ...(options.plugins !== undefined ? { plugins: options.plugins } : {}),
    ...(options.publicDir !== undefined ? { publicDir: options.publicDir } : {}),
    css: {
      transformer: "lightningcss",
    },
    worker: {
      format: "es",
      rolldownOptions: {
        treeshake: {
          manualPureFunctions: ["assert"],
        },
        output: {
          minify: OXC_MINIFY,
        },
      },
    },
    build: {
      outDir: options.outDir,
      emptyOutDir: true,
      target: "esnext",
      modulePreload: {
        polyfill: false,
      },
      minify: "oxc",
      rolldownOptions: {
        treeshake: {
          manualPureFunctions: ["assert"],
        },
        output: {
          minify: OXC_MINIFY,
        },
      },
    },
    server: {
      ...options.server,
      headers: serverHeaders,
    },
    preview: {
      headers: coiHeaders,
    },
  });
}
