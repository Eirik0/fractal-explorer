import { type AppStateStore, type AppStateView } from "../../core_protocol/app_state.ts";
import { type AppStateSnapshot } from "../../core_protocol/app_state_api.ts";
import { assert } from "../../core_protocol/assert.ts";
import {
  type ColorStep,
  MAX_COLOR_STEPS,
  MAX_PALETTE_STOPS,
  MIN_COLOR_STEPS,
} from "../../core_protocol/protocol_api.ts";
import {
  type ColorControl,
  type SliderControl,
  createButton,
  createColorSettingRow,
  createDiv,
  createLogSliderSetting,
  createSwatchButton,
} from "./controls_dom.ts";

const MIN_RANDOM_STEPS = 8;
const MAX_RANDOM_STEPS = 64;
const FALLBACK_EDITOR_COLOR = "#ffffff";
const ALWAYS_DISCRETE_SEGMENT_STEPS = 8;
const MAX_DISCRETE_SEGMENT_STEPS = 32;
const MAX_DISCRETE_TOTAL_STEPS = 128;
const MAX_TOTAL_DISCRETE_BANDS = 256;

export interface RgbColor {
  readonly r: number;
  readonly g: number;
  readonly b: number;
}

export function mountColorSettings(store: AppStateStore, signal: AbortSignal): AppStateView {
  return new ColorSettingsView(store, signal);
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

  const discreteFlags = selectDiscreteSegments(stops, totalSteps);
  const gradientStops: string[] = [];
  let cumulativeSteps = 0;

  for (let i = 0; i < stops.length; i += 1) {
    const current = stops[i];
    const next = stops[(i + 1) % stops.length];
    assert(current && next, "Palette stop index out of bounds");
    const [currentHex, steps] = current;
    const [nextHex] = next;
    const endStep = cumulativeSteps + steps;

    if (discreteFlags[i]) {
      appendDiscreteSegmentStops(gradientStops, {
        currentHex,
        nextHex,
        steps,
        startStep: cumulativeSteps,
        totalSteps,
      });
    } else {
      gradientStops.push(`${currentHex} ${formatPercent(cumulativeSteps, totalSteps)}`);
      if (i === stops.length - 1 || discreteFlags[i + 1]) {
        gradientStops.push(`${nextHex} ${formatPercent(endStep, totalSteps)}`);
      }
    }
    cumulativeSteps = endStep;
  }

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

class ColorSettingsView implements AppStateView {
  readonly #store: AppStateStore;
  readonly #signal: AbortSignal;
  readonly #previewBar: HTMLDivElement;
  readonly #swatchesContainer: HTMLDivElement;
  readonly #addButton: HTMLButtonElement;
  readonly #removeButton: HTMLButtonElement;
  readonly #colorEditor: HTMLFieldSetElement;
  readonly #colorControl: ColorControl;
  readonly #stepsControl: SliderControl;
  readonly #swatches: HTMLButtonElement[] = [];
  #lastPalette: readonly ColorStep[] | undefined = undefined;
  #lastSelectedIndex: number | undefined = undefined;

  constructor(store: AppStateStore, signal: AbortSignal) {
    this.#store = store;
    this.#signal = signal;

    const paletteOverview = document.querySelector<HTMLFieldSetElement>("#palette-overview");
    const colorEditor = document.querySelector<HTMLFieldSetElement>("#color-editor");
    const colorEditorControls = document.querySelector<HTMLDivElement>("#color-editor-controls");
    assert(
      paletteOverview && colorEditor && colorEditorControls,
      "Required color settings elements not found in the DOM",
    );

    this.#colorEditor = colorEditor;
    this.#previewBar = createDiv("palette-preview");
    this.#swatchesContainer = createDiv("color-swatches");
    this.#swatchesContainer.setAttribute("role", "group");
    this.#swatchesContainer.setAttribute("aria-label", "Palette colors");
    this.#addButton = createButton(
      "Add Color",
      () => {
        this.#handleAddStop();
      },
      signal,
    );
    this.#removeButton = createButton(
      "Remove Color",
      () => {
        this.#handleRemoveStop();
      },
      signal,
    );

    const actionsRow = createDiv("palette-actions", this.#addButton, this.#removeButton);
    paletteOverview.append(this.#previewBar, actionsRow, this.#swatchesContainer);

    this.#colorControl = createColorSettingRow(
      "Color:",
      FALLBACK_EDITOR_COLOR,
      hex => {
        this.#handleEditSelectedColor(hex);
      },
      signal,
    );
    this.#stepsControl = createLogSliderSetting(
      "Steps:",
      { min: MIN_COLOR_STEPS, max: MAX_COLOR_STEPS },
      MIN_COLOR_STEPS,
      steps => {
        this.#handleEditSelectedSteps(steps);
      },
      signal,
    );
    colorEditorControls.append(this.#colorControl.element, this.#stepsControl.element);
  }

  public sync(state: AppStateSnapshot): void {
    const paletteChanged = state.palette !== this.#lastPalette;
    const selectionChanged = state.selectedColorIndex !== this.#lastSelectedIndex;
    if (!paletteChanged && !selectionChanged) return;

    if (paletteChanged) {
      this.#lastPalette = state.palette;
      this.#reconcileSwatches(state.palette, state.selectedColorIndex);
      this.#addButton.disabled = state.palette.length >= MAX_PALETTE_STOPS;
      this.#previewBar.style.background = formatPaletteBackground(
        state.palette.map((step): readonly [string, number] => [
          rgbToHex(step.r, step.g, step.b),
          step.steps,
        ]),
      );
    } else {
      this.#updateActiveSwatch(this.#lastSelectedIndex, state.selectedColorIndex);
    }

    const selectedStep =
      state.selectedColorIndex === undefined ? undefined : state.palette[state.selectedColorIndex];
    this.#syncSelectedEditor(selectedStep, state.palette.length);
    if (selectionChanged) {
      this.#lastSelectedIndex = state.selectedColorIndex;
      if (state.selectedColorIndex !== undefined) {
        this.#swatches[state.selectedColorIndex]?.scrollIntoView({ block: "nearest" });
      }
    }
  }

  #updateActiveSwatch(previousIndex: number | undefined, nextIndex: number | undefined): void {
    if (previousIndex !== undefined) {
      const previousSwatch = this.#swatches[previousIndex];
      previousSwatch?.classList.toggle("active", false);
      previousSwatch?.setAttribute("aria-pressed", "false");
    }
    if (nextIndex !== undefined) {
      const nextSwatch = this.#swatches[nextIndex];
      nextSwatch?.classList.toggle("active", true);
      nextSwatch?.setAttribute("aria-pressed", "true");
    }
  }

  #syncSelectedEditor(selectedStep: ColorStep | undefined, paletteLength: number): void {
    this.#removeButton.disabled = selectedStep === undefined || paletteLength <= 1;
    this.#colorEditor.classList.toggle("hidden", selectedStep === undefined);
    if (!selectedStep) return;
    this.#colorControl.sync(rgbToHex(selectedStep.r, selectedStep.g, selectedStep.b));
    this.#stepsControl.sync(selectedStep.steps);
  }

  #reconcileSwatches(palette: readonly ColorStep[], selectedIndex: number | undefined): void {
    while (this.#swatches.length < palette.length) {
      const index = this.#swatches.length;
      const swatch = createSwatchButton(() => {
        this.#store.selectColorIndex(index);
      }, this.#signal);
      this.#swatches.push(swatch);
      this.#swatchesContainer.append(swatch);
    }
    while (this.#swatches.length > palette.length) {
      this.#swatches.pop()?.remove();
    }
    for (const [index, step] of palette.entries()) {
      const swatch = this.#swatches[index];
      assert(swatch, "Swatch button must match palette stop index");
      const hex = rgbToHex(step.r, step.g, step.b);
      const label = `${hex} (${step.steps.toString()} steps)`;
      const selected = index === selectedIndex;
      swatch.style.backgroundColor = hex;
      swatch.title = label;
      swatch.ariaLabel = label;
      swatch.classList.toggle("active", selected);
      swatch.setAttribute("aria-pressed", String(selected));
    }
  }

  #handleAddStop(): void {
    const snapshot = this.#store.getSnapshot();
    assert(
      snapshot.palette.length < MAX_PALETTE_STOPS,
      "Add Color button must be disabled at MAX_PALETTE_STOPS",
    );
    const insertIndex =
      snapshot.selectedColorIndex === undefined
        ? snapshot.palette.length
        : snapshot.selectedColorIndex + 1;
    const newStep: ColorStep = {
      r: randomInt(0, 255),
      g: randomInt(0, 255),
      b: randomInt(0, 255),
      steps: randomInt(MIN_RANDOM_STEPS, MAX_RANDOM_STEPS),
    };
    const nextPalette = [
      ...snapshot.palette.slice(0, insertIndex),
      newStep,
      ...snapshot.palette.slice(insertIndex),
    ];
    this.#store.setPalette(nextPalette, insertIndex);
  }

  #handleRemoveStop(): void {
    const snapshot = this.#store.getSnapshot();
    const index = snapshot.selectedColorIndex;
    assert(
      index !== undefined && index < snapshot.palette.length && snapshot.palette.length > 1,
      "Remove Color button must be disabled when one or fewer color stops remain",
    );
    const nextPalette = [...snapshot.palette.slice(0, index), ...snapshot.palette.slice(index + 1)];
    const nextSelected = Math.min(index, nextPalette.length - 1);
    this.#store.setPalette(nextPalette, nextSelected);
  }

  #handleEditSelectedColor(hex: string): void {
    const snapshot = this.#store.getSnapshot();
    const index = snapshot.selectedColorIndex;
    assert(index !== undefined, "Color editor must be hidden when no color stop is selected");
    const existing = snapshot.palette[index];
    assert(existing, "Selected color stop index must be within palette bounds");
    const { r, g, b } = hexToRgb(hex);
    const nextPalette = snapshot.palette.map((step, i) =>
      i === index ? { r, g, b, steps: step.steps } : step,
    );
    this.#store.setPalette(nextPalette, index);
  }

  #handleEditSelectedSteps(steps: number): void {
    const snapshot = this.#store.getSnapshot();
    const index = snapshot.selectedColorIndex;
    assert(index !== undefined, "Color editor must be hidden when no color stop is selected");
    const existing = snapshot.palette[index];
    assert(existing, "Selected color stop index must be within palette bounds");
    const nextPalette = snapshot.palette.map((step, i) =>
      i === index ? { r: step.r, g: step.g, b: step.b, steps } : step,
    );
    this.#store.setPalette(nextPalette, index);
  }
}

function selectDiscreteSegments(
  stops: readonly (readonly [string, number])[],
  totalSteps: number,
): readonly boolean[] {
  let remainingBudget = MAX_TOTAL_DISCRETE_BANDS;
  return stops.map(([, steps]) => {
    const eligible =
      steps <= ALWAYS_DISCRETE_SEGMENT_STEPS
      || (steps <= MAX_DISCRETE_SEGMENT_STEPS && totalSteps <= MAX_DISCRETE_TOTAL_STEPS);
    if (!eligible || steps > remainingBudget) {
      return false;
    }
    remainingBudget -= steps;
    return true;
  });
}

function appendDiscreteSegmentStops(
  output: string[],
  segment: {
    readonly currentHex: string;
    readonly nextHex: string;
    readonly steps: number;
    readonly startStep: number;
    readonly totalSteps: number;
  },
): void {
  const currentRgb = hexToRgb(segment.currentHex);
  const nextRgb = hexToRgb(segment.nextHex);
  for (let step = 0; step < segment.steps; step += 1) {
    const ratio = step / segment.steps;
    const color =
      step === 0
        ? segment.currentHex
        : rgbToHex(
            Math.round(ratio * (nextRgb.r - currentRgb.r) + currentRgb.r),
            Math.round(ratio * (nextRgb.g - currentRgb.g) + currentRgb.g),
            Math.round(ratio * (nextRgb.b - currentRgb.b) + currentRgb.b),
          );
    const bandStart = formatPercent(segment.startStep + step, segment.totalSteps);
    const bandEnd = formatPercent(segment.startStep + step + 1, segment.totalSteps);
    output.push(`${color} ${bandStart} ${bandEnd}`);
  }
}

function formatPercent(step: number, totalSteps: number): string {
  if (step === totalSteps) {
    return "100%";
  }
  return `${((step / totalSteps) * 100).toFixed(2)}%`;
}

function randomInt(min: number, max: number): number {
  return Math.floor(Math.random() * (max - min + 1)) + min;
}

function channelToHex(channel: number): string {
  return channel.toString(16).padStart(2, "0");
}
