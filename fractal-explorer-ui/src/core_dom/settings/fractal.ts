import { type AppStateStore, type AppStateView } from "../../core_protocol/app_state.ts";
import { type AppStateSnapshot } from "../../core_protocol/app_state_api.ts";
import { assert } from "../../core_protocol/assert.ts";
import { type ExplorerCommands } from "../../core_protocol/explorer_commands.ts";
import {
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  type FractalDescriptor,
} from "../../core_protocol/protocol_api.ts";
import {
  type SliderBounds,
  createDiv,
  createSelectRow,
  createSliderSetting,
} from "./controls_dom.ts";

type FractalKind = FractalDescriptor["fractal"];

const LABEL_MANDELBROT = "Mandelbrot";
const LABEL_JULIA = "Julia";
const JULIA_PARAM_BOUNDS: SliderBounds = { min: -2, max: 2, step: 0.001 };

const FRACTAL_OPTIONS: readonly (readonly [FractalKind, string])[] = [
  [FRACTAL_MANDELBROT, LABEL_MANDELBROT],
  [FRACTAL_JULIA, LABEL_JULIA],
];

export function mountFractalSettings(
  store: AppStateStore,
  commands: ExplorerCommands,
  signal: AbortSignal,
): AppStateView {
  const fractalSettings = document.querySelector<HTMLFieldSetElement>("#fractal-settings");
  assert(fractalSettings, "Required fractal settings element not found in the DOM");

  const initial = store.getSnapshot();
  const selectControl = createSelectRow(
    "Fractal:",
    FRACTAL_OPTIONS,
    initial.fractal.fractal,
    nextFractal => {
      commands.setFractalKind(nextFractal);
    },
    signal,
  );

  const cxControl = createSliderSetting(
    "cx:",
    JULIA_PARAM_BOUNDS,
    initial.lastJulia.cx,
    cx => {
      store.setJuliaParams(cx, store.getSnapshot().lastJulia.cy);
    },
    signal,
  );

  const cyControl = createSliderSetting(
    "cy:",
    JULIA_PARAM_BOUNDS,
    initial.lastJulia.cy,
    cy => {
      store.setJuliaParams(store.getSnapshot().lastJulia.cx, cy);
    },
    signal,
  );

  const fractalParams = createDiv("settings-group-body", cxControl.element, cyControl.element);
  fractalSettings.append(selectControl.element, fractalParams);

  return {
    sync: (state: AppStateSnapshot): void => {
      selectControl.sync(state.fractal.fractal);
      const isJulia = state.fractal.fractal === FRACTAL_JULIA;
      fractalParams.classList.toggle("hidden", !isJulia);
      cxControl.sync(state.lastJulia.cx);
      cyControl.sync(state.lastJulia.cy);
    },
  };
}
