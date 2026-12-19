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
  createStatusNote,
  createStatusPill,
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
  public readonly attributes = new Map<string, string>();
  readonly #listeners = new Map<string, Set<Listener>>();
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
  public removed = false;

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public get valueAsNumber(): number {
    return Number(this.value);
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public remove(): void {
    this.removed = true;
  }

  public append(...nodes: (FakeControlElement | string)[]): void {
    this.children.push(...nodes);
  }

  public addEventListener(
    event: string,
    listener: Listener,
    options?: AddEventListenerOptions,
  ): void {
    const existing = this.#listeners.get(event) ?? new Set<Listener>();
    existing.add(listener);
    this.#listeners.set(event, existing);
    options?.signal?.addEventListener("abort", () => {
      existing.delete(listener);
    });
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
  void it("builds buttons, swatch buttons, divs, color rows, and checkbox rows with idempotent sync", () => {
    withFakeDocument(() => {
      const abort = new AbortController();
      let clicks = 0;
      const button = createButton(
        "Reset",
        () => {
          clicks += 1;
        },
        abort.signal,
      ) as unknown as FakeControlElement;
      assert.equal(button.type, "button");
      assert.equal(button.textContent, "Reset");
      button.dispatch("click");
      assert.equal(clicks, 1);

      let swatchClicks = 0;
      const swatch = createSwatchButton(() => {
        swatchClicks += 1;
      }, abort.signal) as unknown as FakeControlElement;
      assert.equal(swatch.classList.has("color-swatch"), true);
      swatch.dispatch("click");
      assert.equal(swatchClicks, 1);

      const box = createDiv("custom-box", "hello") as unknown as FakeControlElement;
      assert.equal(box.classList.has("custom-box"), true);
      assert.deepEqual(box.children, ["hello"]);

      const seenColors: string[] = [];
      const colorControl = createColorSettingRow(
        "Color:",
        "#112233",
        next => {
          seenColors.push(next);
        },
        abort.signal,
      );
      const colorInput = (colorControl.element as unknown as FakeControlElement).findAllByTag(
        "input",
      )[0];
      assert.ok(colorInput);
      colorInput.dispatch("input");
      colorInput.value = "#445566";
      colorInput.dispatch("input");
      assert.deepEqual(seenColors, ["#445566"]);

      colorControl.sync("#778899");
      assert.equal(colorInput.value, "#778899");
      assert.deepEqual(seenColors, ["#445566"]);

      const seenChecks: boolean[] = [];
      const checkboxControl = createCheckboxSettingRow(
        "HiDPI:",
        true,
        next => {
          seenChecks.push(next);
        },
        abort.signal,
      );
      const checkboxInput = (checkboxControl.element as unknown as FakeControlElement).findAllByTag(
        "input",
      )[0];
      assert.ok(checkboxInput);
      checkboxInput.checked = false;
      checkboxInput.dispatch("change");
      assert.deepEqual(seenChecks, [false]);

      checkboxControl.sync(true);
      assert.equal(checkboxInput.checked, true);
      assert.deepEqual(seenChecks, [false]);

      abort.abort();
      button.dispatch("click");
      assert.equal(clicks, 1);
    });
  });

  void it("validates <select> membership via options.find and syncs without firing onChange", () => {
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
      );
      const select = (row.element as unknown as FakeControlElement).findAllByTag("select")[0];
      assert.ok(select);
      select.value = "beta";
      select.dispatch("change");
      assert.deepEqual(selected, ["beta"]);

      row.sync("alpha");
      assert.equal(select.value, "alpha");
      assert.deepEqual(selected, ["beta"]);

      select.value = "tampered";
      assert.throws(() => {
        select.dispatch("change");
      }, /Selected option must exist in options/u);

      const setting = createSelectSetting("Mode:", [["alpha", "Alpha"]], "alpha", () => {});
      assert.equal(
        (setting.element as unknown as FakeControlElement).classList.has("setting-control"),
        true,
      );
    });
  });

  void it("synchronizes linear/logarithmic sliders, dynamic max bounds, and bitmask checkboxes", () => {
    withFakeDocument(() => {
      const linearValues: number[] = [];
      const sliderControl = createSliderSetting(
        "Threads:",
        { min: 1, max: 8, step: 1 },
        4,
        next => {
          linearValues.push(next);
        },
      );
      const [numberInput, rangeInput] = (
        sliderControl.element as unknown as FakeControlElement
      ).findAllByTag("input");
      assert.ok(numberInput);
      assert.ok(rangeInput);

      rangeInput.value = "6";
      rangeInput.dispatch("input");
      assert.equal(numberInput.value, "6");

      numberInput.value = "not-a-number";
      numberInput.dispatch("input");
      numberInput.dispatch("change");
      assert.equal(numberInput.value, "6");

      sliderControl.sync(12, 16);
      assert.equal(numberInput.max, "16");
      assert.equal(rangeInput.max, "16");
      assert.equal(numberInput.value, "12");
      assert.equal(rangeInput.value, "12");
      assert.deepEqual(linearValues, [6]);

      const logValues: number[] = [];
      const logControl = createLogSliderSetting("Steps:", { min: 1, max: 1000 }, 10, next => {
        logValues.push(next);
      });
      const [logNumber, logRange] = (
        logControl.element as unknown as FakeControlElement
      ).findAllByTag("input");
      assert.ok(logNumber && logRange);
      logRange.value = "2";
      logRange.dispatch("input");
      assert.deepEqual(logValues, [100]);

      logControl.sync(1000);
      assert.equal(logNumber.value, "1000");
      assert.equal(logRange.value, "3");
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
      );
      const [firstBox, secondBox] = (
        maskControl.element as unknown as FakeControlElement
      ).findAllByTag("input");
      assert.ok(firstBox && secondBox);
      assert.equal(firstBox.disabled, false);
      assert.equal(secondBox.disabled, false);

      firstBox.checked = false;
      firstBox.dispatch("change");
      assert.deepEqual(masks, [0b10]);
      assert.equal(firstBox.disabled, false);
      assert.equal(secondBox.disabled, true);

      maskControl.sync(0b01);
      assert.equal(firstBox.checked, true);
      assert.equal(firstBox.disabled, true);
      assert.equal(secondBox.checked, false);
      assert.equal(secondBox.disabled, false);
      assert.deepEqual(masks, [0b10]);
    });
  });

  void it("preserves in-progress numeric input during re-entrant sync and avoids snapping log sliders", () => {
    withFakeDocument(() => {
      let juliaSlider: ReturnType<typeof createSliderSetting> | undefined = undefined;
      juliaSlider = createSliderSetting("cx:", { min: -2, max: 2, step: 0.001 }, -0.8, value => {
        juliaSlider?.sync(value);
      });
      const [cxInput] = (juliaSlider.element as unknown as FakeControlElement).findAllByTag(
        "input",
      );
      assert.ok(cxInput);
      cxInput.value = "-0";
      cxInput.dispatch("input");
      assert.equal(cxInput.value, "-0");

      const iterSlider = createLogSliderSetting(
        "Max Iterations:",
        { min: 1, max: 1_000_000 },
        25_000,
        () => {},
      );
      const [iterInput, iterRange] = (
        iterSlider.element as unknown as FakeControlElement
      ).findAllByTag("input");
      assert.ok(iterInput && iterRange);
      iterRange.value = "4.4";
      iterSlider.sync(25_000);
      assert.equal(iterRange.value, "4.4");
      assert.equal(iterInput.value, "25000");
    });
  });

  void it("locks sliders when max <= min and builds dismissible fallback status notes and pills", () => {
    withFakeDocument(() => {
      const abort = new AbortController();
      const lockedSlider = createSliderSetting(
        "Threads:",
        { min: 1, max: 1, step: 1 },
        1,
        () => {},
      );
      const [numInput, rangeInput] = (
        lockedSlider.element as unknown as FakeControlElement
      ).findAllByTag("input");
      assert.ok(numInput && rangeInput);
      assert.equal(numInput.disabled, true);
      assert.equal(rangeInput.disabled, true);

      lockedSlider.sync(4, 8);
      assert.equal(numInput.disabled, false);
      assert.equal(rangeInput.disabled, false);
      lockedSlider.sync(1, 1);
      assert.equal(numInput.disabled, true);
      assert.equal(rangeInput.disabled, true);

      const note = createStatusNote("Single-threaded mode") as unknown as FakeControlElement;
      assert.equal(note.tagName, "P");
      assert.equal(note.classList.has("setting-note"), true);
      assert.equal(note.textContent, "Single-threaded mode");

      const pill = createStatusPill(
        "Single-threaded mode",
        abort.signal,
      ) as unknown as FakeControlElement;
      assert.equal(pill.attributes.get("role"), "status");
      assert.equal(pill.classList.has("status-pill"), true);
      assert.equal(pill.removed, false);
      const [iconSpan, textSpan] = pill.findAllByTag("span");
      assert.ok(iconSpan && textSpan);
      assert.equal(iconSpan.classList.has("status-pill-icon"), true);
      assert.equal(iconSpan.attributes.get("aria-hidden"), "true");
      assert.equal(iconSpan.textContent, "\u26a0\ufe0f");
      assert.equal(textSpan.textContent, "Single-threaded mode");
      const [dismissBtn] = pill.findAllByTag("button");
      assert.ok(dismissBtn);
      assert.equal(dismissBtn.type, "button");
      assert.equal(dismissBtn.textContent, "\u2715");
      dismissBtn.dispatch("click");
      assert.equal(pill.removed, true);
      abort.abort();
    });
  });
});
