import { assert } from "../assert.ts";

let nextControlId = 0;

function allocateControlId(): string {
  nextControlId += 1;
  return `setting-control-${nextControlId.toString()}`;
}

function channelToHex(channel: number): string {
  return channel.toString(16).padStart(2, "0");
}

function clampNumber(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), max);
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

export function quantizeLogSliderValue(sliderExponent: number, min: number, max: number): number {
  const raw = 10 ** sliderExponent;
  const magnitude = 10 ** Math.max(0, Math.floor(Math.log10(raw)) - 1);
  return clampNumber(Math.round(raw / magnitude) * magnitude, min, max);
}

export function toggleBitMask(mask: number, bitIndex: number, enabled: boolean): number {
  const bit = 1 << bitIndex;
  return enabled ? mask | bit : mask & ~bit;
}

export function isSingleBitMask(mask: number): boolean {
  return mask > 0 && (mask & (mask - 1)) === 0;
}

export function createDiv(className: string, ...children: (Node | string)[]): HTMLDivElement {
  const div = document.createElement("div");
  div.classList.add(className);
  if (children.length > 0) {
    div.append(...children);
  }
  return div;
}

function createRow(...children: (Node | string)[]): HTMLDivElement {
  return createDiv("setting-row", ...children);
}

export function createButton(text: string, onClick: () => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.classList.add("ui-interactive");
  button.type = "button";
  button.textContent = text;
  button.addEventListener("click", onClick);
  return button;
}

export function createSwatchButton(onClick: () => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.classList.add("color-swatch");
  button.type = "button";
  button.addEventListener("click", onClick);
  return button;
}

function createLabel(text: string, htmlFor: string): HTMLLabelElement {
  const label = document.createElement("label");
  label.classList.add("ui-element");
  label.htmlFor = htmlFor;
  label.textContent = text;
  return label;
}

function createSelect<T extends string>(
  options: [T, string][],
  defaultValue: T,
  onChange: (value: T) => void,
): HTMLSelectElement {
  const select = document.createElement("select");
  select.classList.add("ui-interactive");

  for (const [value, label] of options) {
    const optionElement = document.createElement("option");
    optionElement.value = value;
    optionElement.textContent = label;
    if (value === defaultValue) optionElement.selected = true;
    select.append(optionElement);
  }

  select.addEventListener("change", () => {
    onChange(select.value as T);
  });

  return select;
}

export function createSelectRow<T extends string>(
  labelText: string,
  options: [T, string][],
  defaultValue: T,
  onChange: (value: T) => void,
): HTMLDivElement {
  const select = createSelect(options, defaultValue, onChange);
  select.id = allocateControlId();
  const label = createLabel(labelText, select.id);
  return createRow(label, select);
}

export function createSelectSettingRows<T extends string>(
  labelText: string,
  options: [T, string][],
  defaultValue: T,
  onChange: (value: T) => void,
): HTMLDivElement[] {
  const select = createSelect(options, defaultValue, onChange);
  select.id = allocateControlId();
  const label = createLabel(labelText, select.id);
  return [createRow(label), createRow(select)];
}

function createInput(type: "number" | "range", bounds: readonly [number, number, number], value: number): HTMLInputElement {
  const [min, max, step] = bounds;
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.type = type;
  input.min = min.toString();
  input.max = max.toString();
  input.step = step.toString();
  input.value = value.toString();
  return input;
}

interface SliderBindingConfig {
  readonly labelText_: string;
  readonly valueInput_: HTMLInputElement;
  readonly slider_: HTMLInputElement;
  readonly initialValue_: number;
  readonly normalizeNumber_: (raw: number) => number;
  readonly sliderToValue_: () => number;
  readonly valueToSlider_: (value: number) => string;
  readonly onChange_: (value: number) => void;
}

function bindNumberAndSlider(config: SliderBindingConfig): HTMLDivElement[] {
  let currentValue = config.initialValue_;

  const emitIfChanged = (next: number): void => {
    if (next === currentValue) return;
    currentValue = next;
    config.onChange_(next);
  };

  config.slider_.addEventListener("input", () => {
    const next = config.sliderToValue_();
    config.valueInput_.value = next.toString();
    emitIfChanged(next);
  });

  config.valueInput_.addEventListener("input", () => {
    const parsed = config.valueInput_.valueAsNumber;
    if (Number.isNaN(parsed)) return;
    const next = config.normalizeNumber_(parsed);
    config.slider_.value = config.valueToSlider_(next);
    emitIfChanged(next);
  });

  config.valueInput_.addEventListener("change", () => {
    const parsed = config.valueInput_.valueAsNumber;
    const next = Number.isNaN(parsed) ? currentValue : config.normalizeNumber_(parsed);
    config.valueInput_.value = next.toString();
    config.slider_.value = config.valueToSlider_(next);
    emitIfChanged(next);
  });

  config.valueInput_.id = allocateControlId();
  config.slider_.ariaLabel = config.labelText_;

  return [createRow(createLabel(config.labelText_, config.valueInput_.id), config.valueInput_), createRow(config.slider_)];
}

export function createSliderSettingRows(
  labelText: string,
  bounds: readonly [number, number, number],
  value: number,
  onChange: (value: number) => void,
): HTMLDivElement[] {
  const [min, max, step] = bounds;
  const isIntegerStep = Number.isInteger(step);
  const normalize = (raw: number): number => clampNumber(isIntegerStep ? Math.round(raw) : raw, min, max);
  const initialValue = normalize(value);

  const valueInput = createInput("number", bounds, initialValue);
  const slider = createInput("range", bounds, initialValue);

  return bindNumberAndSlider({
    labelText_: labelText,
    valueInput_: valueInput,
    slider_: slider,
    initialValue_: initialValue,
    normalizeNumber_: normalize,
    sliderToValue_: () => normalize(slider.valueAsNumber),
    valueToSlider_: next => next.toString(),
    onChange_: onChange,
  });
}

export function createLogSliderSettingRows(
  labelText: string,
  min: number,
  max: number,
  value: number,
  onChange: (value: number) => void,
): HTMLDivElement[] {
  assert(min >= 1 && max > min, "Logarithmic slider bounds must satisfy 1 <= min < max");
  const normalize = (raw: number): number => clampNumber(Math.round(raw), min, max);
  const initialValue = normalize(value);
  const logMin = Math.log10(min);
  const logMax = Math.log10(max);

  const valueInput = createInput("number", [min, max, 1], initialValue);
  const slider = createInput("range", [logMin, logMax, 0.01], Math.log10(initialValue));

  return bindNumberAndSlider({
    labelText_: labelText,
    valueInput_: valueInput,
    slider_: slider,
    initialValue_: initialValue,
    normalizeNumber_: normalize,
    sliderToValue_: () => quantizeLogSliderValue(slider.valueAsNumber, min, max),
    valueToSlider_: next => Math.log10(next).toString(),
    onChange_: onChange,
  });
}

export function createColorSettingRow(labelText: string, value: string, onChange: (value: string) => void): HTMLDivElement {
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.id = allocateControlId();
  input.type = "color";
  input.value = value;
  let currentValue = input.value;

  input.addEventListener("input", () => {
    if (input.value === currentValue) return;
    currentValue = input.value;
    onChange(currentValue);
  });

  return createRow(createLabel(labelText, input.id), input);
}

export function createCheckboxSettingRow(
  labelText: string,
  checked: boolean,
  onChange: (checked: boolean) => void,
): HTMLDivElement {
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.id = allocateControlId();
  input.type = "checkbox";
  input.checked = checked;

  input.addEventListener("change", () => {
    onChange(input.checked);
  });

  return createRow(createLabel(labelText, input.id), input);
}

function createStackedCheckbox(
  labelText: string,
  checked: boolean,
  onChange: (checked: boolean) => void,
): [HTMLLabelElement, HTMLInputElement] {
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.type = "checkbox";
  input.checked = checked;
  input.addEventListener("change", () => {
    onChange(input.checked);
  });

  const caption = document.createElement("span");
  caption.textContent = labelText;

  const label = document.createElement("label");
  label.classList.add("checkbox-grid-option", "ui-element");
  label.append(caption, input);
  return [label, input];
}

export function createCheckboxMaskSettingRows(
  labelText: string,
  options: readonly (readonly [number, string])[],
  initialMask: number,
  onChange: (mask: number) => void,
): HTMLDivElement[] {
  assert(initialMask > 0, "Checkbox mask must start with at least one option enabled");
  let currentMask = initialMask;
  const inputs: HTMLInputElement[] = [];

  const syncDisabled = (): void => {
    const lockLastEnabled = isSingleBitMask(currentMask);
    for (const input of inputs) {
      input.disabled = lockLastEnabled && input.checked;
    }
  };

  const grid = createDiv("checkbox-grid");
  for (const [bitIndex, optionLabel] of options) {
    const checked = (currentMask & (1 << bitIndex)) !== 0;
    const [optionElement, input] = createStackedCheckbox(optionLabel, checked, nextChecked => {
      const nextMask = toggleBitMask(currentMask, bitIndex, nextChecked);
      assert(nextMask > 0, "Checkbox mask cannot disable the last enabled option");
      currentMask = nextMask;
      syncDisabled();
      onChange(currentMask);
    });
    inputs.push(input);
    grid.append(optionElement);
  }

  syncDisabled();
  return [createRow(createDiv("ui-element", labelText)), grid];
}

class Tab {
  private readonly button_: HTMLButtonElement;
  private readonly content_: HTMLElement;

  constructor(button: HTMLButtonElement, content: HTMLElement) {
    this.button_ = button;
    this.content_ = content;
  }

  public addSelectionListener_(allTabs: Tab[]): void {
    this.button_.addEventListener("click", () => {
      for (const tab of allTabs) {
        tab.setActive_(tab === this);
      }
    });
  }

  private setActive_(active: boolean): void {
    this.button_.classList.toggle("active", active);
    this.content_.classList.toggle("hidden", !active);
  }
}

export function initializeTabs(container: HTMLElement): void {
  const tabButtons = container.querySelectorAll<HTMLButtonElement>(".tab-button");

  const tabs = [...tabButtons].map(button => {
    const tabSelector = button.dataset["tabTarget"];
    assert(tabSelector, "Tab button must have a data-tab-target attribute");
    const tabContent = container.querySelector<HTMLElement>(tabSelector);
    assert(tabContent, `Content for tab ${tabSelector} not found`);
    return new Tab(button, tabContent);
  });

  for (const tab of tabs) {
    tab.addSelectionListener_(tabs);
  }
}
