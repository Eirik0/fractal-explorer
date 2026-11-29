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

export class RenderSettings {
  private readonly worker_: Worker;
  private maxIterations_: number;
  private strategy_: Strategy.RenderStrategyType;

  constructor(
    worker: Worker,
    initialMaxIterations: number,
    initialStrategy: Strategy.RenderStrategyType,
    threads: ThreadConfig,
  ) {
    this.worker_ = worker;
    this.maxIterations_ = initialMaxIterations;
    this.strategy_ = initialStrategy;

    const renderSettings = document.querySelector<HTMLFieldSetElement>("#render-settings");
    assert(renderSettings, "Required render settings element not found in the DOM");

    const strategyRows = createSelectSettingRows("Render Strategy:", STRATEGY_OPTIONS, this.strategy_, strategy => {
      this.strategy_ = strategy;
      this.sendRenderSettings_();
    });
    const maxIterationsRows = createLogSliderSettingRows(
      "Max Iterations:",
      MIN_ITERATIONS,
      MAX_ITERATIONS,
      this.maxIterations_,
      value => {
        this.maxIterations_ = value;
        this.sendRenderSettings_();
      },
    );
    const threadRows = createSliderSettingRows("Threads:", [1, threads.maxThreads, 1], threads.threadCount, value => {
      this.sendThreadSettings_(value);
    });

    renderSettings.append(...strategyRows, ...maxIterationsRows, ...threadRows);
  }

  private sendRenderSettings_(): void {
    const message: WorkerMessage = {
      type: Message.RENDER_SETTINGS,
      maxIterations: this.maxIterations_,
      strategy: this.strategy_,
    };

    this.worker_.postMessage(message);
  }

  private sendThreadSettings_(threadCount: number): void {
    const message: WorkerMessage = {
      type: Message.THREAD_SETTINGS,
      threadCount,
    };

    this.worker_.postMessage(message);
  }
}
