import { assert } from "../../core_protocol/assert.ts";

let nextCoordinateInputId = 0;

const DECIMAL_COORDINATE_RE = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?$/u;

export interface CoordinateInputConfig {
  readonly labelText: string;
  readonly initialValue: number;
  readonly onChange: (value: number) => void;
  readonly signal?: AbortSignal | undefined;
}

export interface CoordinateControl {
  readonly element: HTMLDivElement;
  readonly sync: (value: number) => void;
}

export function createCoordinateInput(config: CoordinateInputConfig): CoordinateControl {
  const input = createCoordinateTextInput(config.initialValue);
  const label = createCoordinateLabel(config.labelText, input.id);
  const element = createFieldContainer(label, input);

  let currentValue = config.initialValue;
  let isEmitting = false;

  const emitIfChanged = (next: number): void => {
    if (next === currentValue) {
      return;
    }
    currentValue = next;
    isEmitting = true;
    try {
      config.onChange(next);
    } finally {
      isEmitting = false;
    }
  };

  attachCoordinateInputListeners(input, () => currentValue, emitIfChanged, config.signal);

  return {
    element,
    sync: (value: number): void => {
      if (isEmitting && value === currentValue) {
        return;
      }
      currentValue = value;
      input.removeAttribute("aria-invalid");
      const parsedExisting = parseDecimalCoordinate(input.value);
      if (document.activeElement === input && parsedExisting === value) {
        return;
      }
      input.value = formatDecimalCoordinate(value);
    },
  };
}

function attachCoordinateInputListeners(
  input: HTMLInputElement,
  getCurrent: () => number,
  emitIfChanged: (next: number) => void,
  signal: AbortSignal | undefined,
): void {
  const options = signal ? { signal } : undefined;

  const commitText = (): void => {
    const parsed = parseDecimalCoordinate(input.value);
    if (parsed === undefined) {
      input.value = formatDecimalCoordinate(getCurrent());
      input.removeAttribute("aria-invalid");
      return;
    }
    input.value = formatDecimalCoordinate(parsed);
    input.removeAttribute("aria-invalid");
    emitIfChanged(parsed);
  };

  input.addEventListener(
    "input",
    () => {
      const parsed = parseDecimalCoordinate(input.value);
      if (parsed === undefined) {
        if (input.value.trim().length > 0) {
          input.setAttribute("aria-invalid", "true");
        } else {
          input.removeAttribute("aria-invalid");
        }
        return;
      }
      input.removeAttribute("aria-invalid");
      emitIfChanged(parsed);
    },
    options,
  );
  input.addEventListener("change", commitText, options);
  input.addEventListener("blur", commitText, options);
}

function createCoordinateTextInput(initialValue: number): HTMLInputElement {
  const input = document.createElement("input");
  input.classList.add("ui-interactive", "coordinate-input");
  input.id = allocateCoordinateInputId();
  input.type = "text";
  input.inputMode = "decimal";
  input.spellcheck = false;
  input.autocomplete = "off";
  input.value = formatDecimalCoordinate(initialValue);
  return input;
}

function createCoordinateLabel(text: string, htmlFor: string): HTMLLabelElement {
  const label = document.createElement("label");
  label.classList.add("setting-label");
  label.htmlFor = htmlFor;
  label.textContent = text;
  return label;
}

function createFieldContainer(...children: Node[]): HTMLDivElement {
  const container = document.createElement("div");
  container.classList.add("coordinate-field");
  container.append(...children);
  return container;
}

function parseDecimalCoordinate(raw: string): number | undefined {
  const trimmed = raw.trim();
  if (!DECIMAL_COORDINATE_RE.test(trimmed)) {
    return undefined;
  }
  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed)) {
    return undefined;
  }
  return parsed === 0 ? 0 : parsed;
}

function formatDecimalCoordinate(value: number): string {
  assert(Number.isFinite(value), "Coordinate value must be finite");
  return (value === 0 ? 0 : value).toString();
}

function allocateCoordinateInputId(): string {
  nextCoordinateInputId += 1;
  return `coordinate-input-${nextCoordinateInputId.toString()}`;
}
