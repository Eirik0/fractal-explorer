import { type FractalDescriptor, type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Fractal from "../fractal.types.ts";
import * as Message from "../message.types.ts";
import * as Strategy from "../strategy.types.ts";
import {
  createButton,
  createLogSliderSettingRows,
  createSelectRow,
  createSelectSettingRows,
  createSliderSettingRows,
} from "./ui.utils.ts";

const LABEL_MANDELBROT = "Mandelbrot";
const LABEL_JULIA = "Julia";
const LABEL_FLOOD_FILL_BREADTH_FIRST = "Flood Fill (Breadth-First)";
const LABEL_FLOOD_FILL_DEPTH_FIRST = "Flood Fill (Depth-First)";
const LABEL_MARIANI_SILVER = "Mariani-Silver (Quadtree)";
const LABEL_SCANLINE = "Scanline";
const MIN_ITERATIONS = 1;
const MAX_ITERATIONS = 1_000_000;
const JULIA_PARAM_BOUNDS: readonly [number, number, number] = [-2, 2, 0.001];

const FRACTAL_OPTIONS: [Fractal.FractalType, string][] = [
  [Fractal.MANDELBROT, LABEL_MANDELBROT],
  [Fractal.JULIA, LABEL_JULIA],
];

const STRATEGY_OPTIONS: [Strategy.RenderStrategyType, string][] = [
  [Strategy.FLOOD_FILL_BREADTH_FIRST, LABEL_FLOOD_FILL_BREADTH_FIRST],
  [Strategy.FLOOD_FILL_DEPTH_FIRST, LABEL_FLOOD_FILL_DEPTH_FIRST],
  [Strategy.MARIANI_SILVER, LABEL_MARIANI_SILVER],
  [Strategy.SCANLINE, LABEL_SCANLINE],
];

export class FractalTabSettings {
  private readonly worker_: Worker;
  private readonly fractalParams_: HTMLDivElement;

  private fractal_: Fractal.FractalType;
  private maxIterations_: number;
  private strategy_: Strategy.RenderStrategyType;
  private cx_ = -0.8;
  private cy_ = 0.156;

  constructor(
    worker: Worker,
    initialFractal: FractalDescriptor,
    initialMaxIterations: number,
    initialStrategy: Strategy.RenderStrategyType,
  ) {
    this.worker_ = worker;
    this.fractal_ = initialFractal.fractal;
    this.maxIterations_ = initialMaxIterations;
    this.strategy_ = initialStrategy;
    if (initialFractal.fractal === Fractal.JULIA) {
      this.cx_ = initialFractal.cx;
      this.cy_ = initialFractal.cy;
    }

    const fractalSelector = document.querySelector<HTMLDivElement>("#fractal-selector");
    const fractalParams = document.querySelector<HTMLDivElement>("#fractal-params");
    const renderSettings = document.querySelector<HTMLFieldSetElement>("#render-settings");

    assert(fractalSelector && fractalParams && renderSettings, "Required fractal settings elements not found in the DOM");

    this.fractalParams_ = fractalParams;
    const selectRow = createSelectRow("Fractal:", FRACTAL_OPTIONS, this.fractal_, fractal => {
      this.fractal_ = fractal;
      this.handleFractalChange_();
    });
    fractalSelector.append(selectRow);
    this.mountRenderSettings_(renderSettings);
    this.buildFractalParams_();
  }

  private mountRenderSettings_(container: HTMLFieldSetElement): void {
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
    const resetViewButton = createButton("Reset View", () => {
      this.sendResetView_();
    });
    container.append(...strategyRows, ...maxIterationsRows, resetViewButton);
  }

  private handleFractalChange_(): void {
    this.buildFractalParams_();
    this.sendFractalSettings_();
  }

  private buildFractalParams_(): void {
    this.fractalParams_.replaceChildren();

    switch (this.fractal_) {
      case Fractal.MANDELBROT: {
        break;
      }
      case Fractal.JULIA: {
        this.buildJuliaSettings_();
        break;
      }
    }
  }

  private buildJuliaSettings_(): void {
    const cxRows = createSliderSettingRows("cx:", JULIA_PARAM_BOUNDS, this.cx_, value => {
      this.cx_ = value;
      this.sendFractalSettings_();
    });

    const cyRows = createSliderSettingRows("cy:", JULIA_PARAM_BOUNDS, this.cy_, value => {
      this.cy_ = value;
      this.sendFractalSettings_();
    });

    this.fractalParams_.append(...cxRows, ...cyRows);
  }

  private sendFractalSettings_(): void {
    let descriptor: FractalDescriptor;
    switch (this.fractal_) {
      case Fractal.MANDELBROT: {
        descriptor = { fractal: Fractal.MANDELBROT };
        break;
      }
      case Fractal.JULIA: {
        descriptor = { fractal: Fractal.JULIA, cx: this.cx_, cy: this.cy_ };
        break;
      }
    }

    const message: WorkerMessage = {
      type: Message.FRACTAL_SETTINGS,
      ...descriptor,
    };

    this.worker_.postMessage(message);
  }

  private sendRenderSettings_(): void {
    const message: WorkerMessage = {
      type: Message.RENDER_SETTINGS,
      maxIterations: this.maxIterations_,
      strategy: this.strategy_,
    };

    this.worker_.postMessage(message);
  }

  private sendResetView_(): void {
    const message: WorkerMessage = {
      type: Message.RESET_VIEW,
    };

    this.worker_.postMessage(message);
  }
}
