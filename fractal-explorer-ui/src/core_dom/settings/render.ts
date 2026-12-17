import { assert } from "../../core_protocol/assert.ts";
import {
  CLIENT_RENDER_SETTINGS,
  CLIENT_THREAD_SETTINGS,
  MAX_ITERATIONS,
  RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
  RENDER_STRATEGY_FLOOD_FILL_DEPTH_FIRST,
  RENDER_STRATEGY_MARIANI_SILVER,
  RENDER_STRATEGY_SCANLINE,
  type RenderStrategyDescriptor,
  type ServerInit,
} from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import {
  createCheckboxMaskSetting,
  createLogSliderSetting,
  createSelectSetting,
  createSliderSetting,
} from "./controls_dom.ts";

const LABEL_FLOOD_FILL_BREADTH_FIRST = "Flood Fill (Breadth-First)";
const LABEL_FLOOD_FILL_DEPTH_FIRST = "Flood Fill (Depth-First)";
const LABEL_MARIANI_SILVER = "Mariani-Silver (Quadtree)";
const LABEL_SCANLINE = "Scanline";
const MIN_ITERATIONS = 1;

const STRATEGY_OPTIONS: [RenderStrategyDescriptor, string][] = [
  [RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST, LABEL_FLOOD_FILL_BREADTH_FIRST],
  [RENDER_STRATEGY_FLOOD_FILL_DEPTH_FIRST, LABEL_FLOOD_FILL_DEPTH_FIRST],
  [RENDER_STRATEGY_MARIANI_SILVER, LABEL_MARIANI_SILVER],
  [RENDER_STRATEGY_SCANLINE, LABEL_SCANLINE],
];

const PASS_OPTIONS: readonly (readonly [number, string])[] = [
  [0, "1/4096"],
  [1, "1/256"],
  [2, "1/64"],
  [3, "1/16"],
  [4, "1/4"],
  [5, "1x"],
  [6, "4x"],
  [7, "16x"],
  [8, "64x"],
  [9, "256x"],
  [10, "1024x"],
  [11, "4096x"],
];

export function mountRenderSettings(transport: RenderTransport, init: ServerInit): void {
  const renderSettings = document.querySelector<HTMLFieldSetElement>("#render-settings");
  assert(renderSettings, "Required render settings element not found in the DOM");

  let maxIterations = init.maxIterations;
  let strategy = init.strategy;
  let passMask = init.passMask;

  const sendRenderSettings = (): void => {
    transport.sendClientMessage({
      type: CLIENT_RENDER_SETTINGS,
      maxIterations,
      strategy,
      passMask,
    });
  };

  const strategySetting = createSelectSetting(
    "Render Strategy:",
    STRATEGY_OPTIONS,
    strategy,
    nextStrategy => {
      strategy = nextStrategy;
      sendRenderSettings();
    },
  );
  const maxIterationsSetting = createLogSliderSetting(
    "Max Iterations:",
    MIN_ITERATIONS,
    MAX_ITERATIONS,
    maxIterations,
    nextMaxIterations => {
      maxIterations = nextMaxIterations;
      sendRenderSettings();
    },
  );
  const samplingSetting = createCheckboxMaskSetting(
    "Sampling:",
    PASS_OPTIONS,
    passMask,
    nextPassMask => {
      passMask = nextPassMask;
      sendRenderSettings();
    },
  );
  const threadsSetting = createSliderSetting(
    "Threads:",
    [1, init.threads.maxThreads, 1],
    init.threads.threadCount,
    threadCount => {
      transport.sendClientMessage({
        type: CLIENT_THREAD_SETTINGS,
        threadCount,
      });
    },
  );

  renderSettings.append(strategySetting, maxIterationsSetting, samplingSetting, threadsSetting);
}
