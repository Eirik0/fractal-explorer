import { type ColorStep, type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Message from "../message.types.ts";
import {
  createButton,
  createColorSettingRow,
  createDiv,
  createLogSliderSetting,
  createSwatchButton,
} from "./ui.utils.ts";

const MIN_COLOR_STEPS = 1;
const MAX_COLOR_STEPS = 4_096;
const MAX_PALETTE_STOPS = 256;
const MIN_RANDOM_STEPS = 8;
const MAX_RANDOM_STEPS = 64;

function channelToHex(channel: number): string {
  return channel.toString(16).padStart(2, "0");
}

export function rgbToHex(r: number, g: number, b: number): string {
  return `#${channelToHex(r)}${channelToHex(g)}${channelToHex(b)}`;
}

export function hexToRgb(hex: string): [number, number, number] {
  const r = Number.parseInt(hex.slice(1, 3), 16);
  const g = Number.parseInt(hex.slice(3, 5), 16);
  const b = Number.parseInt(hex.slice(5, 7), 16);
  return [r, g, b];
}

function randomInt(min: number, max: number): number {
  return Math.floor(Math.random() * (max - min + 1)) + min;
}

function randomColor(): string {
  return rgbToHex(randomInt(0, 255), randomInt(0, 255), randomInt(0, 255));
}

export function formatPaletteBackground(stops: readonly (readonly [string, number])[]): string {
  const firstStop = stops[0];
  if (!firstStop) {
    return "#ffffff";
  }
  if (stops.length === 1) {
    return firstStop[0];
  }

  let totalSteps = 0;
  for (const [, steps] of stops) {
    totalSteps += steps;
  }

  let cumulativeSteps = 0;
  const gradientStops = stops.map(([color, steps]) => {
    const percent = (cumulativeSteps / totalSteps) * 100;
    cumulativeSteps += steps;
    return `${color} ${percent.toFixed(2)}%`;
  });
  gradientStops.push(`${firstStop[0]} 100%`);

  return `linear-gradient(to right, ${gradientStops.join(", ")})`;
}

class ColorStop {
  public readonly swatch_: HTMLButtonElement;
  private color_: string;
  private steps_: number;

  constructor(color: string, steps: number, onSelect: (stop: ColorStop) => void) {
    this.color_ = color;
    this.steps_ = steps;
    this.swatch_ = createSwatchButton(() => {
      onSelect(this);
    });
    this.updateSwatch_();
  }

  public getColor_(): string {
    return this.color_;
  }

  public setColor_(color: string): void {
    this.color_ = color;
    this.updateSwatch_();
  }

  public getSteps_(): number {
    return this.steps_;
  }

  public setSteps_(steps: number): void {
    this.steps_ = steps;
    this.updateSwatch_();
  }

  public setActive_(active: boolean): void {
    this.swatch_.classList.toggle("active", active);
  }

  public toColorStep_(): ColorStep {
    const [r, g, b] = hexToRgb(this.color_);
    return { r, g, b, steps: this.steps_ };
  }

  private updateSwatch_(): void {
    const label = `${this.color_} (${this.steps_.toString()} steps)`;
    this.swatch_.style.backgroundColor = this.color_;
    this.swatch_.title = label;
    this.swatch_.ariaLabel = label;
  }
}

class ColorSettings {
  private readonly worker_: Worker;
  private readonly previewBar_: HTMLDivElement;
  private readonly swatchesContainer_: HTMLDivElement;
  private readonly addButton_: HTMLButtonElement;
  private readonly removeButton_: HTMLButtonElement;
  private readonly colorEditor_: HTMLFieldSetElement;
  private readonly colorEditorControls_: HTMLDivElement;
  private readonly stops_: ColorStop[] = [];
  private selectedStop_: ColorStop | undefined = undefined;

  constructor(worker: Worker, initialPalette: readonly ColorStep[]) {
    this.worker_ = worker;
    const paletteOverview = document.querySelector<HTMLFieldSetElement>("#palette-overview");
    const colorEditor = document.querySelector<HTMLFieldSetElement>("#color-editor");
    const colorEditorControls = document.querySelector<HTMLDivElement>("#color-editor-controls");

    assert(
      paletteOverview && colorEditor && colorEditorControls,
      "Required color settings elements not found in the DOM",
    );

    this.colorEditor_ = colorEditor;
    this.colorEditorControls_ = colorEditorControls;
    this.previewBar_ = createDiv("palette-preview");
    this.swatchesContainer_ = createDiv("color-swatches");

    this.addButton_ = createButton("Add Color", () => {
      assert(
        this.stops_.length < MAX_PALETTE_STOPS,
        "Add Color button must be disabled at MAX_PALETTE_STOPS",
      );
      const stop = this.insertStopAfterSelected_(
        randomColor(),
        randomInt(MIN_RANDOM_STEPS, MAX_RANDOM_STEPS),
      );
      this.selectStop_(stop);
      this.handlePaletteChange_();
    });
    this.removeButton_ = createButton("Remove Color", () => {
      assert(
        this.selectedStop_,
        "Remove Color button must be disabled when no color stop is selected",
      );
      this.removeStop_(this.selectedStop_);
    });
    const actionsRow = createDiv("palette-actions", this.addButton_, this.removeButton_);

    paletteOverview.append(this.previewBar_, actionsRow, this.swatchesContainer_);

    for (const step of initialPalette) {
      this.appendStop_(rgbToHex(step.r, step.g, step.b), step.steps);
    }
    this.selectStop_(this.stops_.at(-1));
    this.updatePreview_();
  }

  private newStop_(color: string, steps: number): ColorStop {
    return new ColorStop(color, steps, selected => {
      this.selectStop_(selected);
    });
  }

  private appendStop_(color: string, steps: number): ColorStop {
    const stop = this.newStop_(color, steps);
    this.stops_.push(stop);
    this.swatchesContainer_.append(stop.swatch_);
    return stop;
  }

  private insertStopAfterSelected_(color: string, steps: number): ColorStop {
    if (!this.selectedStop_) {
      return this.appendStop_(color, steps);
    }
    const stop = this.newStop_(color, steps);
    const selectedIndex = this.stops_.indexOf(this.selectedStop_);
    assert(selectedIndex !== -1, "Selected color stop not found in palette");
    this.stops_.splice(selectedIndex + 1, 0, stop);
    this.selectedStop_.swatch_.after(stop.swatch_);
    return stop;
  }

  private selectStop_(stop: ColorStop | undefined): void {
    this.selectedStop_ = stop;
    this.addButton_.disabled = this.stops_.length >= MAX_PALETTE_STOPS;
    this.removeButton_.disabled = !stop;
    for (const candidate of this.stops_) {
      candidate.setActive_(candidate === stop);
    }
    stop?.swatch_.scrollIntoView({ block: "nearest" });
    this.buildColorEditor_();
  }

  private removeStop_(stop: ColorStop): void {
    const index = this.stops_.indexOf(stop);
    assert(index !== -1, "Selected color stop not found in palette");
    this.stops_.splice(index, 1);
    stop.swatch_.remove();

    const nextStop = this.stops_[Math.min(index, this.stops_.length - 1)];
    this.selectStop_(nextStop);
    this.handlePaletteChange_();
  }

  private buildColorEditor_(): void {
    this.colorEditorControls_.replaceChildren();
    const stop = this.selectedStop_;
    this.colorEditor_.classList.toggle("hidden", !stop);
    if (!stop) return;

    const colorRow = createColorSettingRow("Color:", stop.getColor_(), value => {
      stop.setColor_(value);
      this.handlePaletteChange_();
    });

    const stepsSetting = createLogSliderSetting(
      "Steps:",
      MIN_COLOR_STEPS,
      MAX_COLOR_STEPS,
      stop.getSteps_(),
      value => {
        stop.setSteps_(value);
        this.handlePaletteChange_();
      },
    );

    this.colorEditorControls_.append(colorRow, stepsSetting);
  }

  private handlePaletteChange_(): void {
    this.updatePreview_();
    this.sendColorSettings_();
  }

  private updatePreview_(): void {
    const stops = this.stops_.map((stop): [string, number] => [stop.getColor_(), stop.getSteps_()]);
    this.previewBar_.style.background = formatPaletteBackground(stops);
  }

  private sendColorSettings_(): void {
    const message: WorkerMessage = {
      type: Message.COLOR_SETTINGS,
      palette: this.stops_.map(stop => stop.toColorStep_()),
    };

    this.worker_.postMessage(message);
  }
}

export function mountColorSettings(worker: Worker, initialPalette: readonly ColorStep[]): void {
  new ColorSettings(worker, initialPalette);
}
