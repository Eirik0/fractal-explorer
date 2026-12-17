import { assert } from "../../core_protocol/assert.ts";
import {
  CLIENT_COLOR_SETTINGS,
  type ColorStep,
  MAX_COLOR_STEPS,
  MAX_PALETTE_STOPS,
} from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import {
  createButton,
  createColorSettingRow,
  createDiv,
  createLogSliderSetting,
  createSwatchButton,
} from "./controls_dom.ts";

const MIN_COLOR_STEPS = 1;
const MIN_RANDOM_STEPS = 8;
const MAX_RANDOM_STEPS = 64;

export interface RgbColor {
  readonly r: number;
  readonly g: number;
  readonly b: number;
}

export function mountColorSettings(
  transport: RenderTransport,
  initialPalette: readonly ColorStep[],
): void {
  new ColorSettings(transport, initialPalette);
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

export function rgbToHex(r: number, g: number, b: number): string {
  return `#${channelToHex(r)}${channelToHex(g)}${channelToHex(b)}`;
}

export function hexToRgb(hex: string): RgbColor {
  const r = Number.parseInt(hex.slice(1, 3), 16);
  const g = Number.parseInt(hex.slice(3, 5), 16);
  const b = Number.parseInt(hex.slice(5, 7), 16);
  return { r, g, b };
}

class ColorSettings {
  readonly #transport: RenderTransport;
  readonly #previewBar: HTMLDivElement;
  readonly #swatchesContainer: HTMLDivElement;
  readonly #addButton: HTMLButtonElement;
  readonly #removeButton: HTMLButtonElement;
  readonly #colorEditor: HTMLFieldSetElement;
  readonly #colorEditorControls: HTMLDivElement;
  readonly #stops: ColorStop[] = [];
  #selectedStop: ColorStop | undefined = undefined;

  constructor(transport: RenderTransport, initialPalette: readonly ColorStep[]) {
    this.#transport = transport;
    const paletteOverview = document.querySelector<HTMLFieldSetElement>("#palette-overview");
    const colorEditor = document.querySelector<HTMLFieldSetElement>("#color-editor");
    const colorEditorControls = document.querySelector<HTMLDivElement>("#color-editor-controls");

    assert(
      paletteOverview && colorEditor && colorEditorControls,
      "Required color settings elements not found in the DOM",
    );

    this.#colorEditor = colorEditor;
    this.#colorEditorControls = colorEditorControls;
    this.#previewBar = createDiv("palette-preview");
    this.#swatchesContainer = createDiv("color-swatches");

    this.#addButton = createButton("Add Color", () => {
      assert(
        this.#stops.length < MAX_PALETTE_STOPS,
        "Add Color button must be disabled at MAX_PALETTE_STOPS",
      );
      const stop = this.#insertStopAfterSelected(
        randomColor(),
        randomInt(MIN_RANDOM_STEPS, MAX_RANDOM_STEPS),
      );
      this.#selectStop(stop);
      this.#handlePaletteChange();
    });
    this.#removeButton = createButton("Remove Color", () => {
      assert(
        this.#selectedStop,
        "Remove Color button must be disabled when no color stop is selected",
      );
      this.#removeStop(this.#selectedStop);
    });
    const actionsRow = createDiv("palette-actions", this.#addButton, this.#removeButton);

    paletteOverview.append(this.#previewBar, actionsRow, this.#swatchesContainer);

    for (const step of initialPalette) {
      this.#appendStop(rgbToHex(step.r, step.g, step.b), step.steps);
    }
    this.#selectStop(this.#stops.at(-1));
    this.#updatePreview();
  }

  #insertStopAfterSelected(color: string, steps: number): ColorStop {
    if (!this.#selectedStop) {
      return this.#appendStop(color, steps);
    }
    const stop = this.#newStop(color, steps);
    const selectedIndex = this.#stops.indexOf(this.#selectedStop);
    assert(selectedIndex !== -1, "Selected color stop not found in palette");
    this.#stops.splice(selectedIndex + 1, 0, stop);
    this.#selectedStop.swatch.after(stop.swatch);
    return stop;
  }

  #appendStop(color: string, steps: number): ColorStop {
    const stop = this.#newStop(color, steps);
    this.#stops.push(stop);
    this.#swatchesContainer.append(stop.swatch);
    return stop;
  }

  #newStop(color: string, steps: number): ColorStop {
    return new ColorStop(color, steps, selected => {
      this.#selectStop(selected);
    });
  }

  #removeStop(stop: ColorStop): void {
    const index = this.#stops.indexOf(stop);
    assert(index !== -1, "Selected color stop not found in palette");
    this.#stops.splice(index, 1);
    stop.swatch.remove();

    const nextStop = this.#stops[Math.min(index, this.#stops.length - 1)];
    this.#selectStop(nextStop);
    this.#handlePaletteChange();
  }

  #selectStop(stop: ColorStop | undefined): void {
    this.#selectedStop = stop;
    this.#addButton.disabled = this.#stops.length >= MAX_PALETTE_STOPS;
    this.#removeButton.disabled = !stop;
    for (const candidate of this.#stops) {
      candidate.setActive(candidate === stop);
    }
    stop?.swatch.scrollIntoView({ block: "nearest" });
    this.#buildColorEditor();
  }

  #buildColorEditor(): void {
    this.#colorEditorControls.replaceChildren();
    const stop = this.#selectedStop;
    this.#colorEditor.classList.toggle("hidden", !stop);
    if (!stop) return;

    const colorRow = createColorSettingRow("Color:", stop.getColor(), value => {
      stop.setColor(value);
      this.#handlePaletteChange();
    });

    const stepsSetting = createLogSliderSetting(
      "Steps:",
      MIN_COLOR_STEPS,
      MAX_COLOR_STEPS,
      stop.getSteps(),
      value => {
        stop.setSteps(value);
        this.#handlePaletteChange();
      },
    );

    this.#colorEditorControls.append(colorRow, stepsSetting);
  }

  #handlePaletteChange(): void {
    this.#updatePreview();
    this.#sendColorSettings();
  }

  #updatePreview(): void {
    const stops = this.#stops.map((stop): [string, number] => [stop.getColor(), stop.getSteps()]);
    this.#previewBar.style.background = formatPaletteBackground(stops);
  }

  #sendColorSettings(): void {
    this.#transport.sendClientMessage({
      type: CLIENT_COLOR_SETTINGS,
      palette: this.#stops.map(stop => stop.toColorStep()),
    });
  }
}

class ColorStop {
  public readonly swatch: HTMLButtonElement;
  #color: string;
  #steps: number;

  constructor(color: string, steps: number, onSelect: (stop: ColorStop) => void) {
    this.#color = color;
    this.#steps = steps;
    this.swatch = createSwatchButton(() => {
      onSelect(this);
    });
    this.#updateSwatch();
  }

  public getColor(): string {
    return this.#color;
  }

  public setColor(color: string): void {
    this.#color = color;
    this.#updateSwatch();
  }

  public getSteps(): number {
    return this.#steps;
  }

  public setSteps(steps: number): void {
    this.#steps = steps;
    this.#updateSwatch();
  }

  public setActive(active: boolean): void {
    this.swatch.classList.toggle("active", active);
  }

  public toColorStep(): ColorStep {
    const { r, g, b } = hexToRgb(this.#color);
    return { r, g, b, steps: this.#steps };
  }

  #updateSwatch(): void {
    const label = `${this.#color} (${this.#steps.toString()} steps)`;
    this.swatch.style.backgroundColor = this.#color;
    this.swatch.title = label;
    this.swatch.ariaLabel = label;
  }
}

function randomColor(): string {
  return rgbToHex(randomInt(0, 255), randomInt(0, 255), randomInt(0, 255));
}

function randomInt(min: number, max: number): number {
  return Math.floor(Math.random() * (max - min + 1)) + min;
}

function channelToHex(channel: number): string {
  return channel.toString(16).padStart(2, "0");
}
