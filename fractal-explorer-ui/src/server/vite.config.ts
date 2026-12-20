import process from "node:process";

import { type UserConfig } from "vite";

import { createUiViteConfig } from "../../vite_config.ts";

const devToken = process.env["FRACTAL_EXPLORER_DEV_TOKEN"];

const config: UserConfig = createUiViteConfig({
  entryScript: "./src/server/main.ts",
  outDir: "../target/ui-dist",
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
