import process from "node:process";

import { defineConfig } from "vite";

const devToken = process.env["FRACTAL_EXPLORER_DEV_TOKEN"];

export default defineConfig({
  base: "./",
  css: {
    transformer: "lightningcss",
  },
  worker: {
    format: "es",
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
      ecma: 2020,
      module: true,
      toplevel: true,
      compress: {
        passes: 3,
        /* oxlint-disable project/identifier-case */
        drop_console: true,
        drop_debugger: true,
        unsafe: true,
        unsafe_arrows: true,
        unsafe_methods: true,
        pure_getters: true,
        // Because `assert` is `pure` and returns `void` it will be removed from production builds.
        pure_funcs: ["assert"],
        /* oxlint-enable project/identifier-case */
      },
      mangle: {
        properties: {
          regex: /_$/,
        },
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
