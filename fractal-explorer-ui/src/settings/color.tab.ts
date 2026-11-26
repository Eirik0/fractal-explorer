import { type ColorStep, type WorkerMessage } from "../api";
import { assert } from "../assert";
import * as Message from "../message.types";
import {
  createButton,
  createColorSettingRow,
  createDiv,
  createSliderSettingRows,
  createSwatchButton,
  hexToRgb,
  rgbToHex,
} from "./ui.utils";

const MIN_RANDOM_STEPS = 16;
const MAX_RANDOM_STEPS = 256;

const INITIAL_COLOR_STOPS: [string, number][] = [
  [rgbToHex(0, 7, 100), 32],
  [rgbToHex(32, 107, 203), 48],
  [rgbToHex(237, 255, 255), 64],
  [rgbToHex(255, 170, 0), 48],
  [rgbToHex(120, 14, 72), 64],
];

function randomInt(min: number, max: number): number {
  return Math.floor(Math.random() * (max - min + 1)) + min;
}

function randomColor(): string {
  return rgbToHex(randomInt(0, 255), randomInt(0, 255), randomInt(0, 255));
}

class ColorStop {
  public readonly swatch_: HTMLButtonElement;

  constructor(
    private color_: string,
    private steps_: number,
    onSelect: (stop: ColorStop) => void,
  ) {
    this.swatch_ = createSwatchButton(() => {
      onSelect(this);
    });
    this.updateSwatch_();
  }

  public getColor_(): string {
    return this.color_;
  }

  public setColor_(color: string) {
    this.color_ = color;
    this.updateSwatch_();
  }

  public getSteps_(): number {
    return this.steps_;
  }

  public setSteps_(steps: number) {
    this.steps_ = steps;
    this.updateSwatch_();
  }

  public setActive_(active: boolean) {
    this.swatch_.classList.toggle("active", active);
  }

  public toColorStep_(): ColorStep {
    const [r, g, b] = hexToRgb(this.color_);
    return { r, g, b, steps: this.steps_ };
  }

  private updateSwatch_() {
    this.swatch_.style.backgroundColor = this.color_;
    this.swatch_.title = `${this.color_} (${this.steps_.toString()} steps)`;
  }
}

export class ColorTabSettings {
  private readonly previewBar_: HTMLDivElement;
  private readonly swatchesContainer_: HTMLDivElement;
  private readonly colorEditor_: HTMLDivElement;
  private readonly stops_: ColorStop[] = [];
  private selectedStop_: ColorStop | undefined = undefined;

  constructor(private readonly worker_: Worker) {
    const paletteOverview = document.querySelector<HTMLDivElement>("#palette-overview");
    const colorEditor = document.querySelector<HTMLDivElement>("#color-editor");

    assert(paletteOverview && colorEditor, "Required color settings elements not found in the DOM");

    this.colorEditor_ = colorEditor;
    this.previewBar_ = createDiv("palette-preview");
    this.swatchesContainer_ = createDiv("color-swatches");

    const addButton = createButton("Add Color", () => {
      const stop = this.createStop_(randomColor(), randomInt(MIN_RANDOM_STEPS, MAX_RANDOM_STEPS));
      this.selectStop_(stop);
      this.handlePaletteChange_();
    });

    paletteOverview.append(this.previewBar_, this.swatchesContainer_, addButton);

    for (const [color, steps] of INITIAL_COLOR_STOPS) {
      this.createStop_(color, steps);
    }
    this.selectStop_(this.stops_[0]);
    this.handlePaletteChange_();
  }

  private createStop_(color: string, steps: number): ColorStop {
    const stop = new ColorStop(color, steps, selected => {
      this.selectStop_(selected);
    });
    this.stops_.push(stop);
    this.swatchesContainer_.append(stop.swatch_);
    return stop;
  }

  private selectStop_(stop: ColorStop | undefined) {
    this.selectedStop_ = stop;
    for (const candidate of this.stops_) {
      candidate.setActive_(candidate === stop);
    }
    this.buildColorEditor_();
  }

  private removeStop_(stop: ColorStop) {
    const index = this.stops_.indexOf(stop);
    if (index === -1) return;
    this.stops_.splice(index, 1);
    stop.swatch_.remove();

    const nextStop = this.stops_[Math.min(index, this.stops_.length - 1)];
    this.selectStop_(nextStop);
    this.handlePaletteChange_();
  }

  private buildColorEditor_() {
    this.colorEditor_.innerHTML = "";
    const stop = this.selectedStop_;
    this.colorEditor_.classList.toggle("hidden", !stop);
    if (!stop) return;

    const colorRow = createColorSettingRow("Color:", stop.getColor_(), value => {
      stop.setColor_(value);
      this.handlePaletteChange_();
    });

    const stepRows = createSliderSettingRows("Steps:", "1", "1000", "1", stop.getSteps_(), Number.parseInt, parsed => {
      if (parsed < 1) return;
      stop.setSteps_(parsed);
      this.handlePaletteChange_();
    });

    const removeButton = createButton("Remove Color", () => {
      this.removeStop_(stop);
    });

    this.colorEditor_.append(colorRow, ...stepRows, removeButton);
  }

  private handlePaletteChange_() {
    this.updatePreview_();
    this.sendColorSettings_();
  }

  private updatePreview_() {
    const firstStop = this.stops_[0];
    if (!firstStop) {
      this.previewBar_.style.background = "#ffffff";
      return;
    }
    if (this.stops_.length === 1) {
      this.previewBar_.style.background = firstStop.getColor_();
      return;
    }

    let totalSteps = 0;
    for (const stop of this.stops_) {
      totalSteps += stop.getSteps_();
    }

    let cumulativeSteps = 0;
    const gradientStops = this.stops_.map(stop => {
      const percent = (cumulativeSteps / totalSteps) * 100;
      cumulativeSteps += stop.getSteps_();
      return `${stop.getColor_()} ${percent.toFixed(2)}%`;
    });
    gradientStops.push(`${firstStop.getColor_()} 100%`);

    this.previewBar_.style.background = `linear-gradient(to right, ${gradientStops.join(", ")})`;
  }

  private sendColorSettings_() {
    const message: WorkerMessage = {
      type: Message.COLOR_SETTINGS,
      palette: this.stops_.map(stop => stop.toColorStep_()),
    };

    this.worker_.postMessage(message);
  }
}
