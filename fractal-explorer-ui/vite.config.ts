import { defineConfig } from "vite";

// TODO: consider html minification - vite-plugin-html-minifier-terser?
export default defineConfig({
  // Force vite to generate relative links
  base: "./",
  css: {
    transformer: "lightningcss",
  },
  worker: {
    format: "es",
    rolldownOptions: {
      output: {
        minify: true,
      },
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "esnext",
    modulePreload: {
      polyfill: false,
    },
    // Using terser allows for maximum minification.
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
        booleans_as_integers: true,
        unsafe_arrows: true,
        unsafe_math: true,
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
      "/api": {
        target: "http://127.0.0.1:3000",
        changeOrigin: true,
        secure: false,
      },
      "/ws": {
        target: "ws://127.0.0.1:3000",
        ws: true,
        changeOrigin: true,
      },
    },
  },
});
