import { assert } from "../assert.ts";

let nextControlId = 0;

function allocateControlId(): string {
  nextControlId += 1;
  return `setting-control-${nextControlId.toString()}`;
}

function clampNumber(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), max);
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

function createControl(...children: (Node | string)[]): HTMLDivElement {
  return createDiv("setting-control", ...children);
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
  label.classList.add("setting-label");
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
    const match = options.find(([candidate]) => candidate === select.value);
    assert(match !== undefined, "Selected option must exist in options");
    onChange(match[0]);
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

export function createSelectSetting<T extends string>(
  labelText: string,
  options: [T, string][],
  defaultValue: T,
  onChange: (value: T) => void,
): HTMLDivElement {
  const select = createSelect(options, defaultValue, onChange);
  select.id = allocateControlId();
  const label = createLabel(labelText, select.id);
  return createControl(label, select);
}

function createInput(
  type: "number" | "range",
  bounds: readonly [number, number, number],
  value: number,
): HTMLInputElement {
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
  readonly labelText: string;
  readonly valueInput: HTMLInputElement;
  readonly slider: HTMLInputElement;
  readonly initialValue: number;
  readonly normalizeNumber: (raw: number) => number;
  readonly sliderToValue: () => number;
  readonly valueToSlider: (value: number) => string;
  readonly onChange: (value: number) => void;
}

function bindNumberAndSlider(config: SliderBindingConfig): HTMLDivElement {
  let currentValue = config.initialValue;

  const emitIfChanged = (next: number): void => {
    if (next === currentValue) return;
    currentValue = next;
    config.onChange(next);
  };

  config.slider.addEventListener("input", () => {
    const next = config.sliderToValue();
    config.valueInput.value = next.toString();
    emitIfChanged(next);
  });

  config.valueInput.addEventListener("input", () => {
    const parsed = config.valueInput.valueAsNumber;
    if (Number.isNaN(parsed)) return;
    const next = config.normalizeNumber(parsed);
    config.slider.value = config.valueToSlider(next);
    emitIfChanged(next);
  });

  config.valueInput.addEventListener("change", () => {
    const parsed = config.valueInput.valueAsNumber;
    const next = Number.isNaN(parsed) ? currentValue : config.normalizeNumber(parsed);
    config.valueInput.value = next.toString();
    config.slider.value = config.valueToSlider(next);
    emitIfChanged(next);
  });

  config.valueInput.id = allocateControlId();
  config.slider.ariaLabel = config.labelText;

  return createControl(
    createRow(createLabel(config.labelText, config.valueInput.id), config.valueInput),
    config.slider,
  );
}

export function createSliderSetting(
  labelText: string,
  bounds: readonly [number, number, number],
  value: number,
  onChange: (value: number) => void,
): HTMLDivElement {
  const [min, max, step] = bounds;
  const isIntegerStep = Number.isInteger(step);
  const normalize = (raw: number): number =>
    clampNumber(isIntegerStep ? Math.round(raw) : raw, min, max);
  const initialValue = normalize(value);

  const valueInput = createInput("number", bounds, initialValue);
  const slider = createInput("range", bounds, initialValue);

  return bindNumberAndSlider({
    labelText,
    valueInput,
    slider,
    initialValue,
    normalizeNumber: normalize,
    sliderToValue: () => normalize(slider.valueAsNumber),
    valueToSlider: next => next.toString(),
    onChange,
  });
}

export function createLogSliderSetting(
  labelText: string,
  min: number,
  max: number,
  value: number,
  onChange: (value: number) => void,
): HTMLDivElement {
  assert(min >= 1 && max > min, "Logarithmic slider bounds must satisfy 1 <= min < max");
  const normalize = (raw: number): number => clampNumber(Math.round(raw), min, max);
  const initialValue = normalize(value);
  const logMin = Math.log10(min);
  const logMax = Math.log10(max);

  const valueInput = createInput("number", [min, max, 1], initialValue);
  const slider = createInput("range", [logMin, logMax, 0.01], Math.log10(initialValue));

  return bindNumberAndSlider({
    labelText,
    valueInput,
    slider,
    initialValue,
    normalizeNumber: normalize,
    sliderToValue: () => quantizeLogSliderValue(slider.valueAsNumber, min, max),
    valueToSlider: next => Math.log10(next).toString(),
    onChange,
  });
}

export function createColorSettingRow(
  labelText: string,
  value: string,
  onChange: (value: string) => void,
): HTMLDivElement {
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
  label.classList.add("checkbox-grid-option");
  label.append(caption, input);
  return [label, input];
}

export function createCheckboxMaskSetting(
  labelText: string,
  options: readonly (readonly [number, string])[],
  initialMask: number,
  onChange: (mask: number) => void,
): HTMLDivElement {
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
  return createControl(createDiv("setting-label", labelText), grid);
}
