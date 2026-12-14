import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  createButton,
  createCheckboxMaskSetting,
  createCheckboxSettingRow,
  createColorSettingRow,
  createDiv,
  createLogSliderSetting,
  createSelectRow,
  createSelectSetting,
  createSliderSetting,
  createSwatchButton,
} from "./controls_dom.ts";

type Listener = () => void;

class FakeControlElement {
  public readonly tagName: string;

  public readonly classList = {
    tokens: new Set<string>(),
    add: (...items: string[]): void => {
      for (const item of items) {
        this.classList.tokens.add(item);
      }
    },
    has: (item: string): boolean => this.classList.tokens.has(item),
  };

  public readonly children: (FakeControlElement | string)[] = [];
  readonly #listeners = new Map<string, Listener[]>();
  public id = "";
  public type = "";
  public textContent = "";
  public htmlFor = "";
  public value = "";
  public min = "";
  public max = "";
  public step = "";
  public ariaLabel = "";
  public checked = false;
  public disabled = false;
  public selected = false;

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public get valueAsNumber(): number {
    return Number(this.value);
  }

  public append(...nodes: (FakeControlElement | string)[]): void {
    this.children.push(...nodes);
  }

  public addEventListener(event: string, listener: Listener): void {
    const existing = this.#listeners.get(event) ?? [];
    existing.push(listener);
    this.#listeners.set(event, existing);
  }

  public dispatch(event: string): void {
    for (const listener of this.#listeners.get(event) ?? []) {
      listener();
    }
  }

  public findAllByTag(tag: string): FakeControlElement[] {
    const target = tag.toUpperCase();
    const found: FakeControlElement[] = [];
    for (const child of this.children) {
      if (typeof child !== "string") {
        if (child.tagName === target) found.push(child);
        found.push(...child.findAllByTag(target));
      }
    }
    return found;
  }
}

function withFakeDocument(run: () => void): void {
  const target = globalThis as Record<string, unknown>;
  const previous = Object.getOwnPropertyDescriptor(target, "document");
  Object.defineProperty(target, "document", {
    value: {
      createElement: (tag: string): FakeControlElement => new FakeControlElement(tag),
    },
    configurable: true,
    writable: true,
  });
  try {
    run();
  } finally {
    if (previous) {
      Object.defineProperty(target, "document", previous);
    } else {
      Reflect.deleteProperty(target, "document");
    }
  }
}

void describe("controls_dom builders", () => {
  void it("builds buttons, swatch buttons, divs, color rows, and checkbox rows", () => {
    withFakeDocument(() => {
      let clicks = 0;
      const button = createButton("Reset", () => {
        clicks += 1;
      }) as unknown as FakeControlElement;
      assert.equal(button.type, "button");
      assert.equal(button.textContent, "Reset");
      button.dispatch("click");
      assert.equal(clicks, 1);

      let swatchClicks = 0;
      const swatch = createSwatchButton(() => {
        swatchClicks += 1;
      }) as unknown as FakeControlElement;
      assert.equal(swatch.classList.has("color-swatch"), true);
      swatch.dispatch("click");
      assert.equal(swatchClicks, 1);

      const box = createDiv("custom-box", "hello") as unknown as FakeControlElement;
      assert.equal(box.classList.has("custom-box"), true);
      assert.deepEqual(box.children, ["hello"]);

      const seenColors: string[] = [];
      const colorRow = createColorSettingRow("Color:", "#112233", next => {
        seenColors.push(next);
      }) as unknown as FakeControlElement;
      const colorInput = colorRow.findAllByTag("input")[0];
      assert.ok(colorInput);
      colorInput.dispatch("input");
      colorInput.value = "#445566";
      colorInput.dispatch("input");
      assert.deepEqual(seenColors, ["#445566"]);

      const seenChecks: boolean[] = [];
      const checkboxRow = createCheckboxSettingRow("HiDPI:", true, next => {
        seenChecks.push(next);
      }) as unknown as FakeControlElement;
      const checkboxInput = checkboxRow.findAllByTag("input")[0];
      assert.ok(checkboxInput);
      checkboxInput.checked = false;
      checkboxInput.dispatch("change");
      assert.deepEqual(seenChecks, [false]);
    });
  });

  void it("validates <select> membership via options.find and rejects unknown option values", () => {
    withFakeDocument(() => {
      const selected: ("alpha" | "beta")[] = [];
      const row = createSelectRow(
        "Mode:",
        [
          ["alpha", "Alpha"],
          ["beta", "Beta"],
        ],
        "alpha",
        value => {
          selected.push(value);
        },
      ) as unknown as FakeControlElement;
      const select = row.findAllByTag("select")[0];
      assert.ok(select);
      select.value = "beta";
      select.dispatch("change");
      assert.deepEqual(selected, ["beta"]);

      select.value = "tampered";
      assert.throws(() => {
        select.dispatch("change");
      }, /Selected option must exist in options/u);

      const setting = createSelectSetting(
        "Mode:",
        [["alpha", "Alpha"]],
        "alpha",
        () => {},
      ) as unknown as FakeControlElement;
      assert.equal(setting.classList.has("setting-control"), true);
    });
  });

  void it("synchronizes linear/logarithmic sliders and locks the last enabled bitmask checkbox", () => {
    withFakeDocument(() => {
      const linearValues: number[] = [];
      const sliderControl = createSliderSetting("Threads:", [1, 8, 1], 4, next => {
        linearValues.push(next);
      }) as unknown as FakeControlElement;
      const [numberInput, rangeInput] = sliderControl.findAllByTag("input");
      assert.ok(numberInput);
      assert.ok(rangeInput);

      rangeInput.value = "6";
      rangeInput.dispatch("input");
      assert.equal(numberInput.value, "6");

      numberInput.value = "not-a-number";
      numberInput.dispatch("input");
      numberInput.dispatch("change");
      assert.equal(numberInput.value, "6");

      const logValues: number[] = [];
      const logControl = createLogSliderSetting("Steps:", 1, 1000, 10, next => {
        logValues.push(next);
      }) as unknown as FakeControlElement;
      const [, logRange] = logControl.findAllByTag("input");
      assert.ok(logRange);
      logRange.value = "2";
      logRange.dispatch("input");
      assert.deepEqual(linearValues, [6]);
      assert.deepEqual(logValues, [100]);

      const masks: number[] = [];
      const maskControl = createCheckboxMaskSetting(
        "Sampling:",
        [
          [0, "1/4096"],
          [1, "1/256"],
        ],
        0b11,
        next => {
          masks.push(next);
        },
      ) as unknown as FakeControlElement;
      const [firstBox, secondBox] = maskControl.findAllByTag("input");
      assert.ok(firstBox);
      assert.ok(secondBox);
      assert.equal(firstBox.disabled, false);
      assert.equal(secondBox.disabled, false);

      firstBox.checked = false;
      firstBox.dispatch("change");
      assert.deepEqual(masks, [0b10]);
      assert.equal(firstBox.disabled, false);
      assert.equal(secondBox.disabled, true);
    });
  });
});
