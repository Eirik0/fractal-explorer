import { type FractalDescriptor, type WorkerMessage } from "../api";
import { assert } from "../assert";
import * as Fractal from "../fractal.types";
import * as Message from "../message.types";
import { clampNumber, createButton, createLogSliderSettingRows, createSelectRow, createSliderSettingRows } from "./ui.utils";

const LABEL_MANDELBROT = "Mandelbrot";
const LABEL_JULIA = "Julia";
const MIN_ITERATIONS = 1;
const MAX_ITERATIONS = 1_000_000;

const FRACTAL_OPTIONS: [Fractal.FractalType, string][] = [
  [Fractal.MANDELBROT, LABEL_MANDELBROT],
  [Fractal.JULIA, LABEL_JULIA],
];

export class FractalTabSettings {
  private readonly fractalParams_: HTMLDivElement;

  private fractal_: Fractal.FractalType;
  private maxIterations_: number;
  private cx_ = -0.8;
  private cy_ = 0.156;

  constructor(
    private readonly worker_: Worker,
    initialFractal: FractalDescriptor,
    initialMaxIterations: number,
  ) {
    this.fractal_ = initialFractal.fractal;
    this.maxIterations_ = clampNumber(initialMaxIterations, MIN_ITERATIONS, MAX_ITERATIONS);
    if (initialFractal.fractal === Fractal.JULIA) {
      this.cx_ = initialFractal.cx;
      this.cy_ = initialFractal.cy;
    }

    const fractalSelector = document.querySelector<HTMLDivElement>("#fractal-selector");
    const fractalParams = document.querySelector<HTMLDivElement>("#fractal-params");
    const renderSettings = document.querySelector<HTMLDivElement>("#render-settings");

    assert(fractalSelector && fractalParams && renderSettings, "Required fractal settings elements not found in the DOM");

    this.fractalParams_ = fractalParams;
    const selectRow = createSelectRow("Fractal:", FRACTAL_OPTIONS, this.fractal_, fractal => {
      this.fractal_ = fractal;
      this.handleFractalChange_();
    });
    const resetViewButton = createButton("Reset View", () => {
      this.sendResetView_();
    });
    fractalSelector.append(selectRow);
    renderSettings.append(...this.createMaxIterationsRows_(), resetViewButton);

    this.buildFractalParams_();
  }

  private handleFractalChange_() {
    this.buildFractalParams_();
    this.sendFractalSettings_();
  }

  private buildFractalParams_() {
    this.fractalParams_.innerHTML = "";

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

  private buildJuliaSettings_() {
    const cxRows = createSliderSettingRows("cx:", -2, 2, 0.001, this.cx_, value => {
      this.cx_ = value;
      this.sendFractalSettings_();
    });

    const cyRows = createSliderSettingRows("cy:", -2, 2, 0.001, this.cy_, value => {
      this.cy_ = value;
      this.sendFractalSettings_();
    });

    this.fractalParams_.append(...cxRows, ...cyRows);
  }

  private createMaxIterationsRows_() {
    return createLogSliderSettingRows("Max Iterations:", MIN_ITERATIONS, MAX_ITERATIONS, this.maxIterations_, value => {
      this.maxIterations_ = value;
      this.sendRenderSettings_();
    });
  }

  private sendFractalSettings_() {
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

  private sendRenderSettings_() {
    const message: WorkerMessage = {
      type: Message.RENDER_SETTINGS,
      maxIterations: this.maxIterations_,
    };

    this.worker_.postMessage(message);
  }

  private sendResetView_() {
    const message: WorkerMessage = {
      type: Message.RESET_VIEW,
    };

    this.worker_.postMessage(message);
  }
}
