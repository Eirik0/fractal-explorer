import { type ThreadConfig, type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Message from "../message.types.ts";
import * as Strategy from "../strategy.types.ts";
import { createLogSliderSettingRows, createSelectSettingRows, createSliderSettingRows } from "./ui.utils.ts";

const LABEL_FLOOD_FILL_BREADTH_FIRST = "Flood Fill (Breadth-First)";
const LABEL_FLOOD_FILL_DEPTH_FIRST = "Flood Fill (Depth-First)";
const LABEL_MARIANI_SILVER = "Mariani-Silver (Quadtree)";
const LABEL_SCANLINE = "Scanline";
const MIN_ITERATIONS = 1;
const MAX_ITERATIONS = 1_000_000;

const STRATEGY_OPTIONS: [Strategy.RenderStrategyType, string][] = [
  [Strategy.FLOOD_FILL_BREADTH_FIRST, LABEL_FLOOD_FILL_BREADTH_FIRST],
  [Strategy.FLOOD_FILL_DEPTH_FIRST, LABEL_FLOOD_FILL_DEPTH_FIRST],
  [Strategy.MARIANI_SILVER, LABEL_MARIANI_SILVER],
  [Strategy.SCANLINE, LABEL_SCANLINE],
];

export function mountRenderSettings(
  worker: Worker,
  initialMaxIterations: number,
  initialStrategy: Strategy.RenderStrategyType,
  threads: ThreadConfig,
): void {
  const renderSettings = document.querySelector<HTMLFieldSetElement>("#render-settings");
  assert(renderSettings, "Required render settings element not found in the DOM");

  let maxIterations = initialMaxIterations;
  let strategy = initialStrategy;

  const sendRenderSettings = (): void => {
    const message: WorkerMessage = {
      type: Message.RENDER_SETTINGS,
      maxIterations,
      strategy,
    };
    worker.postMessage(message);
  };

  const strategyRows = createSelectSettingRows("Render Strategy:", STRATEGY_OPTIONS, strategy, nextStrategy => {
    strategy = nextStrategy;
    sendRenderSettings();
  });
  const maxIterationsRows = createLogSliderSettingRows(
    "Max Iterations:",
    MIN_ITERATIONS,
    MAX_ITERATIONS,
    maxIterations,
    nextMaxIterations => {
      maxIterations = nextMaxIterations;
      sendRenderSettings();
    },
  );
  const threadRows = createSliderSettingRows("Threads:", [1, threads.maxThreads, 1], threads.threadCount, threadCount => {
    const message: WorkerMessage = {
      type: Message.THREAD_SETTINGS,
      threadCount,
    };
    worker.postMessage(message);
  });

  renderSettings.append(...strategyRows, ...maxIterationsRows, ...threadRows);
}
