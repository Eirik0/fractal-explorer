import { assert } from "../assert";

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

export function createDiv(className: string, ...children: (Node | string)[]): HTMLDivElement {
  const div = document.createElement("div");
  div.classList.add(className);
  if (children.length > 0) {
    div.append(...children);
  }
  return div;
}

export function createRow(...children: (Node | string)[]): HTMLDivElement {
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

export function createLabel(text: string): HTMLLabelElement {
  const label = document.createElement("label");
  label.classList.add("ui-element");
  label.textContent = text;
  return label;
}

export function createSelect<T extends string>(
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
  const label = createLabel(labelText);
  const select = createSelect(options, defaultValue, onChange);
  return createRow(label, select);
}

export function createInput(
  type: "number" | "range",
  min: string,
  max: string,
  step: string,
  value: string,
): HTMLInputElement {
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.type = type;
  input.min = min;
  input.max = max;
  input.step = step;
  input.value = value;
  input.style.width = type === "number" ? "100px" : "100%";
  return input;
}

export function createLinkedInputs(
  min: string,
  max: string,
  step: string,
  value: string,
  onChange: (value: string) => void,
): [HTMLInputElement, HTMLInputElement] {
  const valueInput = createInput("number", min, max, step, value);
  const slider = createInput("range", min, max, step, value);

  slider.addEventListener("input", () => {
    valueInput.value = slider.value;
    onChange(slider.value);
  });

  valueInput.addEventListener("input", () => {
    slider.value = valueInput.value;
    onChange(valueInput.value);
  });

  return [valueInput, slider];
}

export function createSliderSettingRows(
  labelText: string,
  min: string,
  max: string,
  step: string,
  value: number,
  parser: (value: string) => number,
  onChange: (parsedValue: number) => void,
): HTMLDivElement[] {
  const [valueInput, slider] = createLinkedInputs(min, max, step, value.toString(), stringValue => {
    const parsed = parser(stringValue);
    if (Number.isNaN(parsed)) return;
    onChange(parsed);
  });
  const row1 = createRow(createLabel(labelText), valueInput);
  const row2 = createRow(slider);
  return [row1, row2];
}

export function createColorSettingRow(labelText: string, value: string, onChange: (value: string) => void): HTMLDivElement {
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.type = "color";
  input.value = value;

  input.addEventListener("input", () => {
    onChange(input.value);
  });

  return createRow(createLabel(labelText), input);
}

export function createCheckboxSettingRow(
  labelText: string,
  checked: boolean,
  onChange: (checked: boolean) => void,
): HTMLDivElement {
  const input = document.createElement("input");
  input.classList.add("ui-interactive");
  input.type = "checkbox";
  input.checked = checked;

  input.addEventListener("change", () => {
    onChange(input.checked);
  });

  return createRow(createLabel(labelText), input);
}

class Tab {
  constructor(
    private readonly button_: HTMLButtonElement,
    private readonly content_: HTMLElement,
  ) {}

  public addSelectionListener_(allTabs: Tab[]): void {
    this.button_.addEventListener("click", () => {
      for (const tab of allTabs) {
        tab.setActive_(tab === this);
      }
    });
  }

  public setActive_(active: boolean): void {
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
