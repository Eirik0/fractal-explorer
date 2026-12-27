import assert from "node:assert/strict";
import { readdirSync } from "node:fs";

import {
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
  SERVER_INIT,
  type ServerInit,
} from "../../../src/core_protocol/protocol_api.ts";

export const DIST_DIR_URL: URL = new URL("../../../../target/ui-dist/", import.meta.url);
export const ASSETS_DIR_URL: URL = new URL("../../../../target/ui-dist/assets/", import.meta.url);
export const WEB_DIST_DIR_URL: URL = new URL("../../../../target/web-dist/", import.meta.url);
export const WEB_ASSETS_DIR_URL: URL = new URL(
  "../../../../target/web-dist/assets/",
  import.meta.url,
);
export const GOLDEN_CLIENT_MESSAGES_URL: URL = new URL(
  "../../../../crates/fractal_state/src/client-messages.golden.json",
  import.meta.url,
);

export function findBuiltAssetUrl(prefix: string, extension: string): URL {
  const matches = readdirSync(ASSETS_DIR_URL).filter(
    name => name.startsWith(prefix) && name.endsWith(extension),
  );
  assert.equal(
    matches.length,
    1,
    `Expected 1 built asset matching ${prefix}*${extension}, found ${matches.length.toString()}`,
  );
  const match = matches[0];
  assert.ok(match);
  return new URL(match, ASSETS_DIR_URL);
}

export function createSampleServerInit(): ServerInit {
  return {
    type: SERVER_INIT,
    threads: { maxThreads: 8, threadCount: 4 },
    fractal: { fractal: FRACTAL_MANDELBROT },
    maxIterations: 25_000,
    strategy: RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
    passMask: 511,
    palette: [{ r: 0, g: 7, b: 100, steps: 32 }],
    presets: [
      {
        id: "seahorse_valley",
        name: "Seahorse Valley",
        subtitle: "Cusp spirals",
        fractal: { fractal: FRACTAL_MANDELBROT },
        view: { centerX: -0.745_428, centerY: 0.113_009, span: 6.0e-4, rotation: 0 },
      },
      {
        id: "julia_spiral_galaxy",
        name: "Spiral Galaxy",
        subtitle: "c = -0.8 + 0.156i",
        fractal: { fractal: FRACTAL_JULIA, cx: -0.8, cy: 0.156 },
        view: { centerX: 0, centerY: 0, span: 3.2, rotation: 0 },
      },
    ],
  };
}
