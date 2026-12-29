import { type AppStateStore, type AppStateView } from "../../core_protocol/app_state.ts";
import { type AppStateSnapshot } from "../../core_protocol/app_state_api.ts";
import { assert } from "../../core_protocol/assert.ts";
import {
  type ExplorerCommands,
  FRACTAL_FAMILY_LABELS,
} from "../../core_protocol/explorer_commands.ts";
import {
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  type FractalDescriptor,
} from "../../core_protocol/protocol_api.ts";
import { createDiv, createSelectRow } from "./controls_dom.ts";
import { createCoordinateInput } from "./coordinate_input_dom.ts";
import { InlineJuliaMap } from "./julia_map/julia_map.ts";

type FractalKind = FractalDescriptor["fractal"];

const FRACTAL_OPTIONS: readonly (readonly [FractalKind, string])[] = [
  [FRACTAL_MANDELBROT, FRACTAL_FAMILY_LABELS[FRACTAL_MANDELBROT]],
  [FRACTAL_JULIA, FRACTAL_FAMILY_LABELS[FRACTAL_JULIA]],
];

export function mountFractalSettings(
  store: AppStateStore,
  commands: ExplorerCommands,
  signal: AbortSignal,
): AppStateView {
  const fractalSettings = document.querySelector<HTMLFieldSetElement>("#fractal-settings");
  const fractalParameters = document.querySelector<HTMLFieldSetElement>("#fractal-parameters");
  assert(
    fractalSettings && fractalParameters,
    "Required fractal settings elements not found in the DOM",
  );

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

  const juliaMap = new InlineJuliaMap(
    initial.lastJulia.cx,
    initial.lastJulia.cy,
    (cx, cy) => {
      store.setJuliaParams(cx, cy);
    },
    signal,
  );

  const cxControl = createCoordinateInput({
    labelText: "cx",
    initialValue: initial.lastJulia.cx,
    onChange: cx => {
      store.setJuliaParams(cx, store.getSnapshot().lastJulia.cy);
    },
    signal,
  });

  const cyControl = createCoordinateInput({
    labelText: "cy",
    initialValue: initial.lastJulia.cy,
    onChange: cy => {
      store.setJuliaParams(store.getSnapshot().lastJulia.cx, cy);
    },
    signal,
  });

  const coordinatesGrid = createDiv("julia-coordinates", cxControl.element, cyControl.element);
  fractalSettings.append(selectControl.element);
  fractalParameters.append(juliaMap.element, coordinatesGrid);

  return {
    sync: (state: AppStateSnapshot): void => {
      selectControl.sync(state.fractal.fractal);
      const isJulia = state.fractal.fractal === FRACTAL_JULIA;
      fractalParameters.classList.toggle("hidden", !isJulia);
      if (!isJulia) {
        juliaMap.cancelPending();
      }
      juliaMap.sync(state.lastJulia.cx, state.lastJulia.cy);
      cxControl.sync(state.lastJulia.cx);
      cyControl.sync(state.lastJulia.cy);
    },
  };
}
