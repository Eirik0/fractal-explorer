import { type FractalDescriptor, type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Fractal from "../fractal.types.ts";
import * as Message from "../message.types.ts";
import { createDiv, createSelectRow, createSliderSetting } from "./ui.utils.ts";

const LABEL_MANDELBROT = "Mandelbrot";
const LABEL_JULIA = "Julia";
const DEFAULT_JULIA_CX = -0.8;
const DEFAULT_JULIA_CY = 0.156;
const JULIA_PARAM_BOUNDS: readonly [number, number, number] = [-2, 2, 0.001];

const FRACTAL_OPTIONS: [Fractal.FractalType, string][] = [
  [Fractal.MANDELBROT, LABEL_MANDELBROT],
  [Fractal.JULIA, LABEL_JULIA],
];

function buildFractalDescriptor(
  fractal: Fractal.FractalType,
  cx: number,
  cy: number,
): FractalDescriptor {
  let descriptor: FractalDescriptor;
  switch (fractal) {
    case Fractal.MANDELBROT: {
      descriptor = { fractal: Fractal.MANDELBROT };
      break;
    }
    case Fractal.JULIA: {
      descriptor = { fractal: Fractal.JULIA, cx, cy };
      break;
    }
  }
  return descriptor;
}

export function mountFractalSettings(worker: Worker, initialFractal: FractalDescriptor): void {
  const fractalSettings = document.querySelector<HTMLFieldSetElement>("#fractal-settings");

  assert(fractalSettings, "Required fractal settings element not found in the DOM");

  let fractal: Fractal.FractalType = initialFractal.fractal;
  let cx = initialFractal.fractal === Fractal.JULIA ? initialFractal.cx : DEFAULT_JULIA_CX;
  let cy = initialFractal.fractal === Fractal.JULIA ? initialFractal.cy : DEFAULT_JULIA_CY;

  const fractalParams = createDiv("settings-group-body");

  const sendFractalSettings = (): void => {
    const message: WorkerMessage = {
      type: Message.FRACTAL_SETTINGS,
      ...buildFractalDescriptor(fractal, cx, cy),
    };
    worker.postMessage(message);
  };

  const buildFractalParams = (): void => {
    fractalParams.replaceChildren();
    switch (fractal) {
      case Fractal.MANDELBROT: {
        break;
      }
      case Fractal.JULIA: {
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
