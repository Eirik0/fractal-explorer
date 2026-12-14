import { assert } from "../assert.ts";
import {
  CLIENT_FRACTAL_SETTINGS,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  type FractalDescriptor,
} from "../protocol_api.ts";
import { postClientMessage } from "../worker/worker_transport.ts";
import { createDiv, createSelectRow, createSliderSetting } from "./controls_dom.ts";

type FractalKind = FractalDescriptor["fractal"];

const LABEL_MANDELBROT = "Mandelbrot";
const LABEL_JULIA = "Julia";
const DEFAULT_JULIA_CX = -0.8;
const DEFAULT_JULIA_CY = 0.156;
const JULIA_PARAM_BOUNDS: readonly [number, number, number] = [-2, 2, 0.001];

const FRACTAL_OPTIONS: [FractalKind, string][] = [
  [FRACTAL_MANDELBROT, LABEL_MANDELBROT],
  [FRACTAL_JULIA, LABEL_JULIA],
];

export function mountFractalSettings(worker: Worker, initialFractal: FractalDescriptor): void {
  const fractalSettings = document.querySelector<HTMLFieldSetElement>("#fractal-settings");

  assert(fractalSettings, "Required fractal settings element not found in the DOM");

  let fractal: FractalKind = initialFractal.fractal;
  let cx = initialFractal.fractal === FRACTAL_JULIA ? initialFractal.cx : DEFAULT_JULIA_CX;
  let cy = initialFractal.fractal === FRACTAL_JULIA ? initialFractal.cy : DEFAULT_JULIA_CY;

  const fractalParams = createDiv("settings-group-body");

  const sendFractalSettings = (): void => {
    postClientMessage(worker, {
      type: CLIENT_FRACTAL_SETTINGS,
      fractal: buildFractalDescriptor(fractal, cx, cy),
    });
  };

  const buildFractalParams = (): void => {
    fractalParams.replaceChildren();
    switch (fractal) {
      case FRACTAL_MANDELBROT: {
        break;
      }
      case FRACTAL_JULIA: {
        const cxSetting = createSliderSetting("cx:", JULIA_PARAM_BOUNDS, cx, value => {
          cx = value;
          sendFractalSettings();
        });
        const cySetting = createSliderSetting("cy:", JULIA_PARAM_BOUNDS, cy, value => {
          cy = value;
          sendFractalSettings();
        });
        fractalParams.append(cxSetting, cySetting);
        break;
      }
    }
  };

  const selectRow = createSelectRow("Fractal:", FRACTAL_OPTIONS, fractal, nextFractal => {
    fractal = nextFractal;
    buildFractalParams();
    sendFractalSettings();
  });
  fractalSettings.append(selectRow, fractalParams);
  buildFractalParams();
}

function buildFractalDescriptor(fractal: FractalKind, cx: number, cy: number): FractalDescriptor {
  let descriptor: FractalDescriptor;
  switch (fractal) {
    case FRACTAL_MANDELBROT: {
      descriptor = { fractal: FRACTAL_MANDELBROT };
      break;
    }
    case FRACTAL_JULIA: {
      descriptor = { fractal: FRACTAL_JULIA, cx, cy };
      break;
    }
  }
  return descriptor;
}
