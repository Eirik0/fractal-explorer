import { type FractalDescriptor, type RenderSettings, type WorkerMessage } from "../api";
import { assert } from "../assert";
import * as Fractal from "../fractal.types";
import * as Message from "../message.types";
import { createSelectRow, createSliderSettingRows, initializeTabs } from "./ui.utils";

const LABEL_MANDELBROT = "Mandelbrot";
const LABEL_JULIA = "Julia";

const FRACTAL_OPTIONS: [Fractal.FractalType, string][] = [
  [Fractal.MANDELBROT, LABEL_MANDELBROT],
  [Fractal.JULIA, LABEL_JULIA],
];

const preventPropagation = (event: Event) => {
  event.stopPropagation();
};

class SettingsController {
  private fractalParams_: HTMLDivElement;

  private fractal_: Fractal.FractalType = Fractal.MANDELBROT;
  private settings_: RenderSettings = { maxIterations: 100_000 };
  private cx_ = -0.8;
  private cy_ = 0.156;

  constructor(private worker_: Worker) {
    const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
    const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");
    const fractalSelector = document.querySelector<HTMLDivElement>("#fractal-selector");
    const fractalParams = document.querySelector<HTMLDivElement>("#fractal-params");
    const renderSettings = document.querySelector<HTMLDivElement>("#render-settings");

    assert(
      settingsButton && settingsPane && fractalSelector && fractalParams && renderSettings,
      "Required settings elements not found in the DOM",
    );

    this.fractalParams_ = fractalParams;
    const selectRow = createSelectRow("Fractal:", FRACTAL_OPTIONS, Fractal.MANDELBROT, fractal => {
      this.fractal_ = fractal;
      this.handleFractalChange_();
    });
    fractalSelector.append(selectRow);
    renderSettings.append(...this.createMaxIterationsRows_());

    settingsButton.addEventListener("click", () => settingsPane.classList.toggle("hidden"));
    settingsButton.addEventListener("mousedown", preventPropagation);

    settingsPane.addEventListener("mousedown", preventPropagation);
    settingsPane.addEventListener("wheel", preventPropagation, { passive: false });

    initializeTabs(settingsPane);

    this.handleFractalChange_();
  }

  private handleFractalChange_() {
    this.buildFractalParams_();
    this.sendSettings_();
  }

  private buildFractalParams_() {
    this.fractalParams_.innerHTML = "";

    switch (this.fractal_) {
      case Fractal.MANDELBROT: {
        this.buildMandelbrotSettings_();
        break;
      }
      case Fractal.JULIA: {
        this.buildJuliaSettings_();
        break;
      }
    }
  }

  private buildMandelbrotSettings_() {
    // No Mandelbrot-specific settings for now
  }

  private buildJuliaSettings_() {
    const cxRows = createSliderSettingRows("cx:", "-2", "2", "0.001", this.cx_, Number.parseFloat, parsed => {
      this.cx_ = parsed;
      this.sendSettings_();
    });

    const cyRows = createSliderSettingRows("cy:", "-2", "2", "0.001", this.cy_, Number.parseFloat, parsed => {
      this.cy_ = parsed;
      this.sendSettings_();
    });

    this.fractalParams_.append(...cxRows, ...cyRows);
  }

  private createMaxIterationsRows_() {
    return createSliderSettingRows(
      "Max Iterations:",
      "1000",
      "1000000",
      "1000",
      this.settings_.maxIterations,
      Number.parseInt,
      parsed => {
        this.settings_.maxIterations = parsed;
        this.sendSettings_();
      },
    );
  }

  private sendSettings_() {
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

    const settingsMessage: WorkerMessage = {
      type: Message.SETTINGS,
      ...descriptor,
      ...this.settings_,
    };

    this.worker_.postMessage(settingsMessage);
  }
}

export function initializeSettingsController(worker: Worker) {
  new SettingsController(worker);
}
