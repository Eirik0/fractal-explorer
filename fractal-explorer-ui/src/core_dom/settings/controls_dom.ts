import { assert } from "../../core_protocol/assert.ts";
import {
  clampNumber,
  isSingleBitMask,
  quantizeIntegerStep,
  quantizeLogSliderValue,
  stepIntegerSlider,
  toggleBitMask,
} from "./control_math.ts";

let nextControlId = 0;

export interface SliderBounds {
  readonly min: number;
  readonly max: number;
  readonly step: number;
  readonly sliderStep?: number | undefined;
}

export interface LogSliderBounds {
  readonly min: number;
  readonly max: number;
  readonly sliderMin?: number | undefined;
}

export interface SelectControl<T extends string> {
  readonly element: HTMLDivElement;
  readonly sync: (value: T) => void;
}

export interface SliderControl {
  readonly element: HTMLDivElement;
  readonly sync: (value: number, max?: number) => void;
}

export interface ColorControl {
  readonly element: HTMLDivElement;
  readonly sync: (value: string) => void;
}

export interface CheckboxControl {
  readonly element: HTMLDivElement;
  readonly sync: (checked: boolean) => void;
  readonly setDisabled: (disabled: boolean) => void;
}

export interface CheckboxMaskControl {
  readonly element: HTMLFieldSetElement;
  readonly sync: (mask: number) => void;
}

export interface CheckboxMaskSettingOptions {
  readonly signal?: AbortSignal | undefined;
  readonly gridClass?: string | undefined;
  readonly fullRowBitIndex?: number | undefined;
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
  readonly snapSliderOnInput?: boolean | undefined;
  readonly stepSlider?: ((current: number, direction: -1 | 1) => number) | undefined;
  readonly updateMax?: ((max: number) => boolean) | undefined;
  readonly signal?: AbortSignal | undefined;
}

interface StackedCheckbox {
  readonly optionElement: HTMLLabelElement;
  readonly input: HTMLInputElement;
  readonly bitIndex: number;
}

export function createButton(
  text: string,
  onClick: () => void,
  signal?: AbortSignal,
): HTMLButtonElement {
  const button = document.createElement("button");
  button.classList.add("ui-interactive");
  button.type = "button";
  button.textContent = text;
  button.addEventListener("click", onClick, listenerOptions(signal));
  return button;
}

export function createSwatchButton(onClick: () => void, signal?: AbortSignal): HTMLButtonElement {
  const button = document.createElement("button");
  button.classList.add("color-swatch");
  button.type = "button";
  button.setAttribute("aria-pressed", "false");
  button.addEventListener("click", onClick, listenerOptions(signal));
  return button;
}

export function createSelectRow<T extends string>(
  labelText: string,
  options: readonly (readonly [T, string])[],
  defaultValue: T,
  onChange: (value: T) => void,
  signal?: AbortSignal,
): SelectControl<T> {
  const select = createSelect(options, defaultValue, onChange, signal);
  select.id = allocateControlId();
  const label = createLabel(labelText, select.id);
  return {
    element: createRow(label, select),
    sync: (value: T): void => {
      if (select.value !== value) {
        select.value = value;
      }
    },
  };
}

export function createSelectSetting<T extends string>(
  labelText: string,
  options: readonly (readonly [T, string])[],
  defaultValue: T,
  onChange: (value: T) => void,
  signal?: AbortSignal,
): SelectControl<T> {
  const select = createSelect(options, defaultValue, onChange, signal);
  select.id = allocateControlId();
  const label = createLabel(labelText, select.id);
  return {
    element: createControl(label, select),
    sync: (value: T): void => {
      if (select.value !== value) {
        select.value = value;
      }
    },
  };
}

export function createSliderSetting(
  labelText: string,
  bounds: SliderBounds,
  value: number,
  onChange: (value: number) => void,
  signal?: AbortSignal,
): SliderControl {
  const { min, step, sliderStep } = bounds;
  let currentMax = bounds.max;
  assert(Number.isInteger(step) && step >= 1, "Linear slider step must be an integer >= 1");
  assert(
    sliderStep === undefined || (Number.isInteger(sliderStep) && sliderStep >= step),
    "Optional sliderStep must be an integer >= step on an integer slider",
  );
  const normalize = (raw: number): number => quantizeIntegerStep(raw, min, currentMax, step);
  const quantizeSlider = (raw: number): number =>
    sliderStep !== undefined
      ? quantizeIntegerStep(raw, min, currentMax, sliderStep)
      : normalize(raw);
  const initialValue = normalize(value);

  const inputBounds = { min, max: currentMax, step };
  const valueInput = createInput("number", inputBounds, initialValue);
  const slider = createInput("range", inputBounds, initialValue);

  const syncLockedState = (): void => {
    const locked = currentMax <= min;
    valueInput.disabled = locked;
    slider.disabled = locked;
  };

  syncLockedState();

  return bindNumberAndSlider({
    labelText,
    valueInput,
    slider,
    initialValue,
    normalizeNumber: normalize,
    sliderToValue: () => quantizeSlider(slider.valueAsNumber),
    valueToSlider: next => next.toString(),
    onChange,
    snapSliderOnInput: sliderStep !== undefined,
    stepSlider:
      sliderStep !== undefined
        ? (current, direction): number =>
            stepIntegerSlider(current, min, currentMax, sliderStep, direction)
        : undefined,
    updateMax: (nextMax: number): boolean => {
      if (nextMax === currentMax) return false;
      currentMax = nextMax;
      const maxStr = nextMax.toString();
      valueInput.max = maxStr;
      slider.max = maxStr;
      syncLockedState();
      return true;
    },
    signal,
  });
}

export function createLogSliderSetting(
  labelText: string,
  bounds: LogSliderBounds,
  value: number,
  onChange: (value: number) => void,
  signal?: AbortSignal,
): SliderControl {
  const { min, max } = bounds;
  const sliderMin = bounds.sliderMin ?? min;
  assert(
    min >= 1 && sliderMin >= min && max > sliderMin,
    "Logarithmic slider bounds must satisfy 1 <= min <= sliderMin < max",
  );
  const normalize = (raw: number): number => clampNumber(Math.round(raw), min, max);
  const initialValue = normalize(value);
  const logMin = Math.log10(sliderMin);
  const logMax = Math.log10(max);
  const valueToSlider = (next: number): string => Math.log10(Math.max(next, sliderMin)).toString();

  const valueInput = createInput("number", { min, max, step: 1 }, initialValue);
  const slider = createInput(
    "range",
    { min: logMin, max: logMax, step: 0.01 },
    Math.log10(Math.max(initialValue, sliderMin)),
  );

  return bindNumberAndSlider({
    labelText,
    valueInput,
    slider,
    initialValue,
    normalizeNumber: normalize,
    sliderToValue: () => quantizeLogSliderValue(slider.valueAsNumber, sliderMin, max),
    valueToSlider,
    onChange,
    signal,
  });
}

export function createColorSettingRow(
  labelText: string,
  value: string,
  onChange: (value: string) => void,
  signal?: AbortSignal,
): ColorControl {
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.id = allocateControlId();
  input.type = "color";
  input.value = value;
  let currentValue = input.value;

  input.addEventListener(
    "input",
    () => {
      if (input.value === currentValue) return;
      currentValue = input.value;
      onChange(currentValue);
    },
    listenerOptions(signal),
  );

  return {
    element: createRow(createLabel(labelText, input.id), input),
    sync: (next: string): void => {
      if (next === currentValue && input.value === next) return;
      currentValue = next;
      input.value = next;
    },
  };
}

export function createCheckboxSettingRow(
  labelText: string,
  checked: boolean,
  onChange: (checked: boolean) => void,
  signal?: AbortSignal,
): CheckboxControl {
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.id = allocateControlId();
  input.type = "checkbox";
  input.checked = checked;

  input.addEventListener(
    "change",
    () => {
      onChange(input.checked);
    },
    listenerOptions(signal),
  );

  return {
    element: createRow(createLabel(labelText, input.id), input),
    sync: (next: boolean): void => {
      if (input.checked !== next) {
        input.checked = next;
      }
    },
    setDisabled: (disabled: boolean): void => {
      if (input.disabled !== disabled) {
        input.disabled = disabled;
      }
    },
  };
}

export function createCheckboxMaskSetting(
  labelText: string,
  options: readonly (readonly [number, string])[],
  initialMask: number,
  onChange: (mask: number) => void,
  settings?: CheckboxMaskSettingOptions,
): CheckboxMaskControl {
  assert(initialMask > 0, "Checkbox mask must start with at least one option enabled");
  const signal = settings?.signal;
  const fullRowBitIndex = settings?.fullRowBitIndex;
  let currentMask = initialMask;
  let matchedFullRow = false;
  const boxes: StackedCheckbox[] = [];

  const syncDisabled = (): void => {
    const lockLastEnabled = isSingleBitMask(currentMask);
    for (const box of boxes) {
      box.input.disabled = lockLastEnabled && box.input.checked;
    }
  };

  const grid = createDiv("checkbox-grid");
  if (settings?.gridClass) {
    grid.classList.add(settings.gridClass);
  }
  for (const [bitIndex, optionLabel] of options) {
    const checked = (currentMask & (1 << bitIndex)) !== 0;
    const box = createStackedCheckbox(
      bitIndex,
      optionLabel,
      checked,
      nextChecked => {
        const nextMask = toggleBitMask(currentMask, bitIndex, nextChecked);
        assert(nextMask > 0, "Checkbox mask cannot disable the last enabled option");
        currentMask = nextMask;
        syncDisabled();
        onChange(currentMask);
      },
      signal,
    );
    if (bitIndex === fullRowBitIndex) {
      box.optionElement.classList.add("checkbox-grid-option-full");
      matchedFullRow = true;
    }
    boxes.push(box);
    grid.append(box.optionElement);
  }

  assert(
    fullRowBitIndex === undefined || matchedFullRow,
    "Checkbox mask fullRowBitIndex must match a configured option",
  );
  syncDisabled();
  const fieldset = createSettingFieldset(labelText, grid);

  return {
    element: fieldset,
    sync: (nextMask: number): void => {
      assert(nextMask > 0, "Checkbox mask must have at least one option enabled");
      if (nextMask === currentMask) return;
      currentMask = nextMask;
      for (const box of boxes) {
        box.input.checked = (currentMask & (1 << box.bitIndex)) !== 0;
      }
      syncDisabled();
    },
  };
}

export function createDiv(className: string, ...children: (Node | string)[]): HTMLDivElement {
  const div = document.createElement("div");
  div.classList.add(className);
  if (children.length > 0) {
    div.append(...children);
  }
  return div;
}

export function createStatusNote(text: string): HTMLParagraphElement {
  const note = document.createElement("p");
  note.classList.add("setting-note");
  note.textContent = text;
  return note;
}

function bindNumberAndSlider(config: SliderBindingConfig): SliderControl {
  let currentValue = config.initialValue;
  let isEmitting = false;
  const options = listenerOptions(config.signal);

  const emitIfChanged = (next: number): void => {
    if (next === currentValue) return;
    currentValue = next;
    isEmitting = true;
    try {
      config.onChange(next);
    } finally {
      isEmitting = false;
    }
  };

  bindSliderListeners(config, () => currentValue, emitIfChanged, options);

  config.valueInput.id = allocateControlId();
  config.slider.ariaLabel = config.labelText;
  const element = createControl(
    createRow(createLabel(config.labelText, config.valueInput.id), config.valueInput),
    config.slider,
  );

  return {
    element,
    sync: (rawValue: number, nextMax?: number): void => {
      const maxChanged = nextMax !== undefined && (config.updateMax?.(nextMax) ?? false);
      const next = config.normalizeNumber(rawValue);
      if (isEmitting && next === currentValue && !maxChanged) return;
      const nextText = next.toString();
      if (next === currentValue && !maxChanged && config.valueInput.value === nextText) return;
      currentValue = next;
      config.valueInput.value = nextText;
      config.slider.value = config.valueToSlider(next);
    },
  };
}

function bindSliderListeners(
  config: SliderBindingConfig,
  getCurrent: () => number,
  emitIfChanged: (next: number) => void,
  options: AddEventListenerOptions | undefined,
): void {
  config.slider.addEventListener(
    "input",
    () => {
      const next = config.sliderToValue();
      config.valueInput.value = next.toString();
      if (config.snapSliderOnInput) {
        config.slider.value = config.valueToSlider(next);
      }
      emitIfChanged(next);
    },
    options,
  );
  if (config.stepSlider) {
    const stepSlider = config.stepSlider;
    bindSteppedRangeKeys(
      config.slider,
      direction => {
        const next = stepSlider(getCurrent(), direction);
        config.valueInput.value = next.toString();
        config.slider.value = config.valueToSlider(next);
        emitIfChanged(next);
      },
      options,
    );
  }
  config.valueInput.addEventListener(
    "input",
    () => {
      const parsed = config.valueInput.valueAsNumber;
      if (Number.isNaN(parsed)) return;
      const next = config.normalizeNumber(parsed);
      config.slider.value = config.valueToSlider(next);
      emitIfChanged(next);
    },
    options,
  );
  config.valueInput.addEventListener(
    "change",
    () => {
      const parsed = config.valueInput.valueAsNumber;
      const next = Number.isNaN(parsed) ? getCurrent() : config.normalizeNumber(parsed);
      config.valueInput.value = next.toString();
      config.slider.value = config.valueToSlider(next);
      emitIfChanged(next);
    },
    options,
  );
}

function bindSteppedRangeKeys(
  slider: HTMLInputElement,
  onStep: (direction: -1 | 1) => void,
  options: AddEventListenerOptions | undefined,
): void {
  slider.addEventListener(
    "keydown",
    event => {
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      if (event.key === "ArrowRight" || event.key === "ArrowUp") {
        event.preventDefault();
        onStep(1);
      } else if (event.key === "ArrowLeft" || event.key === "ArrowDown") {
        event.preventDefault();
        onStep(-1);
      }
    },
    options,
  );
}

function createSelect<T extends string>(
  options: readonly (readonly [T, string])[],
  defaultValue: T,
  onChange: (value: T) => void,
  signal?: AbortSignal,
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
  select.value = defaultValue;

  select.addEventListener(
    "change",
    () => {
      const match = options.find(([candidate]) => candidate === select.value);
      assert(match !== undefined, "Selected option must exist in options");
      onChange(match[0]);
    },
    listenerOptions(signal),
  );

  return select;
}

function createInput(
  type: "number" | "range",
  bounds: SliderBounds,
  value: number,
): HTMLInputElement {
  const { min, max, step } = bounds;
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.type = type;
  input.min = min.toString();
  input.max = max.toString();
  input.step = step.toString();
  input.value = value.toString();
  return input;
}

function createStackedCheckbox(
  bitIndex: number,
  labelText: string,
  checked: boolean,
  onChange: (checked: boolean) => void,
  signal?: AbortSignal,
): StackedCheckbox {
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.type = "checkbox";
  input.checked = checked;
  input.addEventListener(
    "change",
    () => {
      onChange(input.checked);
    },
    listenerOptions(signal),
  );

  const caption = document.createElement("span");
  caption.textContent = labelText;

  const optionElement = document.createElement("label");
  optionElement.classList.add("checkbox-grid-option");
  optionElement.append(caption, input);
  return { optionElement, input, bitIndex };
}

function createRow(...children: (Node | string)[]): HTMLDivElement {
  return createDiv("setting-row", ...children);
}

function createControl(...children: (Node | string)[]): HTMLDivElement {
  return createDiv("setting-control", ...children);
}

function createLabel(text: string, htmlFor: string): HTMLLabelElement {
  const label = document.createElement("label");
  label.classList.add("setting-label");
  label.htmlFor = htmlFor;
  label.textContent = text;
  return label;
}

function createSettingFieldset(labelText: string, content: Node): HTMLFieldSetElement {
  const legend = document.createElement("legend");
  legend.classList.add("setting-label");
  legend.textContent = labelText;
  const fieldset = document.createElement("fieldset");
  fieldset.classList.add("setting-fieldset");
  fieldset.append(legend, content);
  return fieldset;
}

function listenerOptions(signal: AbortSignal | undefined): AddEventListenerOptions | undefined {
  return signal ? { signal } : undefined;
}

function allocateControlId(): string {
  nextControlId += 1;
  return `setting-control-${nextControlId.toString()}`;
}
