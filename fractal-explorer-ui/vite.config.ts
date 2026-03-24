import { defineConfig } from "vite"

// TODO: consider html minification - vite-plugin-html-minifier-terser?
export default defineConfig({
  // Force vite to generate relative links
  base: "./",
  // TODO: consider terser - maybe terser for release and default for dev?
  // TODO: consider lightning css
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "esnext",
    modulePreload: {
      polyfill: false,
    },
  },
  esbuild: {
    mangleProps: /_$/,
    drop: ["console", "debugger"],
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
})
