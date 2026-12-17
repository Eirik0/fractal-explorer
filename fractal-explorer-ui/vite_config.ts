import { defineConfig, type UserConfig } from "vite";

export interface UiViteConfigOptions {
  readonly outDir: string;
  readonly server?: UserConfig["server"];
}

export function createUiViteConfig(options: UiViteConfigOptions): UserConfig {
  const oxcMinify = {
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

  return defineConfig({
    base: "./",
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
          minify: oxcMinify,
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
          minify: oxcMinify,
        },
      },
    },
    ...(options.server ? { server: options.server } : {}),
  });
}
