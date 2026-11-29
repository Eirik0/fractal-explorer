import { type FractalDescriptor, type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Fractal from "../fractal.types.ts";
import * as Message from "../message.types.ts";
import { createButton, createDiv, createSelectRow, createSliderSettingRows } from "./ui.utils.ts";

const LABEL_MANDELBROT = "Mandelbrot";
const LABEL_JULIA = "Julia";
const JULIA_PARAM_BOUNDS: readonly [number, number, number] = [-2, 2, 0.001];

const FRACTAL_OPTIONS: [Fractal.FractalType, string][] = [
  [Fractal.MANDELBROT, LABEL_MANDELBROT],
  [Fractal.JULIA, LABEL_JULIA],
];

export class FractalSettings {
  private readonly worker_: Worker;
  private readonly fractalParams_: HTMLDivElement;

  private fractal_: Fractal.FractalType;
  private cx_ = -0.8;
  private cy_ = 0.156;

  constructor(worker: Worker, initialFractal: FractalDescriptor) {
    this.worker_ = worker;
    this.fractal_ = initialFractal.fractal;
    if (initialFractal.fractal === Fractal.JULIA) {
      this.cx_ = initialFractal.cx;
      this.cy_ = initialFractal.cy;
    }

    const fractalSettings = document.querySelector<HTMLFieldSetElement>("#fractal-settings");
    const viewSettings = document.querySelector<HTMLFieldSetElement>("#view-settings");

    assert(fractalSettings && viewSettings, "Required fractal settings elements not found in the DOM");

    this.fractalParams_ = createDiv("settings-group-body");
    const selectRow = createSelectRow("Fractal:", FRACTAL_OPTIONS, this.fractal_, fractal => {
      this.fractal_ = fractal;
      this.handleFractalChange_();
    });
    fractalSettings.append(selectRow, this.fractalParams_);
    this.buildFractalParams_();

    const resetViewButton = createButton("Reset View", () => {
      this.sendResetView_();
    });
    viewSettings.append(resetViewButton);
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

  private sendResetView_(): void {
    const message: WorkerMessage = {
      type: Message.RESET_VIEW,
    };

    this.worker_.postMessage(message);
  }
}
