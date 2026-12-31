import { type AppStateStore, type AppStateView } from "../../core_protocol/app_state.ts";
import { type AppStateSnapshot } from "../../core_protocol/app_state_api.ts";
import { assert } from "../../core_protocol/assert.ts";
import { NATIVE_RESOLUTION_PASS_INDEX, PASS_LABELS } from "../../core_protocol/pass_labels.ts";
import {
  MAX_ITERATIONS,
  MIN_ITERATIONS,
  RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
  RENDER_STRATEGY_FLOOD_FILL_DEPTH_FIRST,
  RENDER_STRATEGY_MARIANI_SILVER,
  RENDER_STRATEGY_SCANLINE,
  type RenderStrategyDescriptor,
} from "../../core_protocol/protocol_api.ts";
import {
  createCheckboxMaskSetting,
  createLogSliderSetting,
  createSelectSetting,
  createSliderSetting,
  createStatusNote,
} from "./controls_dom.ts";

const LABEL_FLOOD_FILL_BREADTH_FIRST = "Flood Fill (Breadth-First)";
const LABEL_FLOOD_FILL_DEPTH_FIRST = "Flood Fill (Depth-First)";
const LABEL_MARIANI_SILVER = "Mariani-Silver (Quadtree)";
const LABEL_SCANLINE = "Scanline";
const ITERATIONS_SLIDER_MIN = 1_000;

const STRATEGY_OPTIONS: readonly (readonly [RenderStrategyDescriptor, string])[] = [
  [RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST, LABEL_FLOOD_FILL_BREADTH_FIRST],
  [RENDER_STRATEGY_FLOOD_FILL_DEPTH_FIRST, LABEL_FLOOD_FILL_DEPTH_FIRST],
  [RENDER_STRATEGY_MARIANI_SILVER, LABEL_MARIANI_SILVER],
  [RENDER_STRATEGY_SCANLINE, LABEL_SCANLINE],
];

const PASS_OPTIONS: readonly (readonly [number, string])[] = PASS_LABELS.map(
  (label, index): readonly [number, string] => [index, label],
);
const SAMPLING_GRID_LAYOUT = {
  gridClass: "checkbox-grid-sampling",
  fullRowBitIndex: NATIVE_RESOLUTION_PASS_INDEX,
} as const;

export function mountRenderSettings(
  store: AppStateStore,
  signal: AbortSignal,
  threadsNotice?: string,
): AppStateView {
  const renderSettings = document.querySelector<HTMLFieldSetElement>("#render-settings");
  assert(renderSettings, "Required render settings element not found in the DOM");

  const initial = store.getSnapshot();
  const strategyControl = createSelectSetting(
    "Render Strategy:",
    STRATEGY_OPTIONS,
    initial.strategy,
    strategy => {
      store.setRenderSettings({ strategy });
    },
    signal,
  );
  const maxIterationsControl = createLogSliderSetting(
    "Max Iterations:",
    { min: MIN_ITERATIONS, max: MAX_ITERATIONS, sliderMin: ITERATIONS_SLIDER_MIN },
    initial.maxIterations,
    maxIterations => {
      store.setRenderSettings({ maxIterations });
    },
    signal,
  );
  const samplingControl = createCheckboxMaskSetting(
    "Sampling:",
    PASS_OPTIONS,
    initial.passMask,
    passMask => {
      store.setRenderSettings({ passMask });
    },
    { signal, ...SAMPLING_GRID_LAYOUT },
  );
  const threadsControl = createSliderSetting(
    "Threads:",
    { min: 1, max: initial.threads.maxThreads, step: 1 },
    initial.threads.threadCount,
    threadCount => {
      store.setThreadCount(threadCount);
    },
    signal,
  );
  if (threadsNotice) {
    threadsControl.element.append(createStatusNote(threadsNotice));
  }

  renderSettings.append(
    strategyControl.element,
    maxIterationsControl.element,
    samplingControl.element,
    threadsControl.element,
  );

  return {
    sync: (state: AppStateSnapshot): void => {
      strategyControl.sync(state.strategy);
      maxIterationsControl.sync(state.maxIterations);
      samplingControl.sync(state.passMask);
      threadsControl.sync(state.threads.threadCount, state.threads.maxThreads);
    },
  };
}
