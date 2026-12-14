import process from "node:process";

import { defineConfig, type UserConfig } from "vite";

const devToken = process.env["FRACTAL_EXPLORER_DEV_TOKEN"];

const config: UserConfig = defineConfig({
  base: "./",
  css: {
    transformer: "lightningcss",
  },
  worker: {
    format: "es",
    rolldownOptions: {
      output: {
        minify: {
          compress: false,
          mangle: false,
          codegen: {
            removeWhitespace: true,
          },
        },
      },
    },
  },
  build: {
    outDir: "../target/ui-dist",
    emptyOutDir: true,
    target: "esnext",
    modulePreload: {
      polyfill: false,
    },
    minify: "terser",
    terserOptions: {
      ecma: 2022,
      module: true,
      toplevel: true,
      compress: {
        passes: 3,
        drop_console: true,
        drop_debugger: true,
        unsafe: true,
        unsafe_arrows: true,
        unsafe_methods: true,
        pure_getters: true,
        // Because `assert` is `pure` and returns `void` it will be removed from production builds.
        pure_funcs: ["assert"],
      },
    },
  },
  server: {
    proxy: {
      "/ws": {
        target: "ws://127.0.0.1:3000",
        ws: true,
        changeOrigin: true,
        ...(devToken ? { headers: { "x-fractal-dev-token": devToken } } : {}),
      },
    },
  },
});

export default config;
