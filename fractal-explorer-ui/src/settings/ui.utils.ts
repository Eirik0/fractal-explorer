import { assert } from "../assert";

export function createRow(...children: (Node | string)[]): HTMLDivElement {
  const row = document.createElement("div");
  row.classList.add("setting-row");
  if (children.length > 0) {
    row.append(...children);
  }
  return row;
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

class Tab {
  constructor(
    private readonly button_: HTMLButtonElement,
    private readonly content_: HTMLElement,
  ) {}

  addSelectionListener_(allTabs: Tab[]) {
    this.button_.addEventListener("click", () => {
      for (const tab of allTabs) {
        tab.setActive_(tab === this);
      }
    });
  }

  setActive_(active: boolean) {
    this.button_.classList.toggle("active", active);
    this.content_.classList.toggle("hidden", !active);
  }
}

export function initializeTabs(container: HTMLElement) {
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
