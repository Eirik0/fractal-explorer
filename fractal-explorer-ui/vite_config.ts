import { defineConfig, type Plugin, type UserConfig } from "vite";

const UI_ROOT = import.meta.dirname;
const HOST_ENTRY_PLACEHOLDER = "./__host_main__.ts";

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
  readonly entryScript: string;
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
  const plugins: NonNullable<UserConfig["plugins"]> = [
    createHostEntryPlugin(options.entryScript),
    ...(options.plugins ?? []),
  ];

  return defineConfig({
    root: UI_ROOT,
    base: "./",
    plugins,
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
      assetsInlineLimit: 0,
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

function createHostEntryPlugin(entryScript: string): Plugin {
  return {
    name: "fractal-host-entry",
    transformIndexHtml: {
      order: "pre",
      handler(html: string): string {
        if (!html.includes(HOST_ENTRY_PLACEHOLDER)) {
          throw new Error(
            `index.html is missing entry script placeholder '${HOST_ENTRY_PLACEHOLDER}'`,
          );
        }
        return html.replace(HOST_ENTRY_PLACEHOLDER, entryScript);
      },
    },
  };
}
