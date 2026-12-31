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
  createSwatchButton,
} from "./controls_dom.ts";

type FakeEvent = Partial<
  Pick<KeyboardEvent, "key" | "altKey" | "ctrlKey" | "metaKey" | "preventDefault">
>;

type Listener = (event?: FakeEvent) => void;

class FakeControlElement {
  public readonly tagName: string;

  public readonly classList = {
    tokens: new Set<string>(),
    add: (...items: string[]): void => {
      for (const item of items) {
        this.classList.tokens.add(item);
      }
    },
    remove: (...items: string[]): void => {
      for (const item of items) {
        this.classList.tokens.delete(item);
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

  public dispatch(event: string, payload?: FakeEvent): void {
    for (const listener of this.#listeners.get(event) ?? []) {
      listener(payload);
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
      assert.equal(swatch.attributes.get("aria-pressed"), "false");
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

      checkboxControl.setDisabled(true);
      assert.equal(checkboxInput.disabled, true);
      checkboxControl.setDisabled(false);
      assert.equal(checkboxInput.disabled, false);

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
          [1, "1/1024"],
        ],
        0b11,
        next => {
          masks.push(next);
        },
        { gridClass: "checkbox-grid-sampling", fullRowBitIndex: 1 },
      );
      const maskElement = maskControl.element as unknown as FakeControlElement;
      assert.equal(maskElement.tagName, "FIELDSET");
      assert.equal(maskElement.classList.has("setting-fieldset"), true);
      const maskLegend = maskElement.findAllByTag("legend")[0];
      assert.ok(maskLegend);
      assert.equal(maskLegend.textContent, "Sampling:");
      const maskGrid = maskElement.findAllByTag("div")[0];
      assert.ok(maskGrid);
      assert.equal(maskGrid.classList.has("checkbox-grid"), true);
      assert.equal(maskGrid.classList.has("checkbox-grid-sampling"), true);
      const maskOptions = maskElement.findAllByTag("label");
      assert.equal(maskOptions.length, 2);
      assert.equal(maskOptions[0]?.classList.has("checkbox-grid-option-full"), false);
      assert.equal(maskOptions[1]?.classList.has("checkbox-grid-option-full"), true);
      assert.throws(() =>
        createCheckboxMaskSetting("Sampling:", [[0, "1/4096"]], 0b1, () => {}, {
          fullRowBitIndex: 5,
        }),
      );
      const [firstBox, secondBox] = maskElement.findAllByTag("input");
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
      let opacitySlider: ReturnType<typeof createSliderSetting> | undefined = undefined;
      opacitySlider = createSliderSetting("Opacity:", { min: 0, max: 100, step: 1 }, 40, value => {
        opacitySlider?.sync(value);
      });
      const [opacityInput] = (opacitySlider.element as unknown as FakeControlElement).findAllByTag(
        "input",
      );
      assert.ok(opacityInput);
      opacityInput.value = "05";
      opacityInput.dispatch("input");
      assert.equal(opacityInput.value, "05");

      const iterValues: number[] = [];
      const iterSlider = createLogSliderSetting(
        "Max Iterations:",
        { min: 1, max: 10_000_000, sliderMin: 1_000 },
        25_000,
        next => {
          iterValues.push(next);
        },
      );
      const [iterInput, iterRange] = (
        iterSlider.element as unknown as FakeControlElement
      ).findAllByTag("input");
      assert.ok(iterInput && iterRange);
      assert.equal(iterInput.min, "1");
      assert.equal(iterInput.max, "10000000");
      assert.equal(iterRange.min, "3");
      assert.equal(iterRange.max, "7");
      iterRange.value = "4.4";
      iterSlider.sync(25_000);
      assert.equal(iterRange.value, "4.4");
      assert.equal(iterInput.value, "25000");

      // Typing below sliderMin preserves the exact typed value while clamping the slider thumb.
      iterInput.value = "200";
      iterInput.dispatch("change");
      assert.equal(iterInput.value, "200");
      assert.equal(iterRange.value, "3");
      assert.deepEqual(iterValues, [200]);

      // Dragging the slider back operates within [sliderMin, max].
      iterRange.value = "5";
      iterRange.dispatch("input");
      assert.equal(iterInput.value, "100000");
      assert.deepEqual(iterValues, [200, 100_000]);
    });
  });

  void it("locks sliders when max <= min and builds fallback status notes", () => {
    withFakeDocument(() => {
      const lockedSlider = createSliderSetting(
        "Threads:",
        { min: 1, max: 1, step: 1 },
        1,
        () => {},
      );
      const [numberInput, rangeInput] = (
        lockedSlider.element as unknown as FakeControlElement
      ).findAllByTag("input");
      assert.ok(numberInput && rangeInput);
      assert.equal(numberInput.disabled, true);
      assert.equal(rangeInput.disabled, true);

      lockedSlider.sync(4, 8);
      assert.equal(numberInput.disabled, false);
      assert.equal(rangeInput.disabled, false);
      lockedSlider.sync(1, 1);
      assert.equal(numberInput.disabled, true);
      assert.equal(rangeInput.disabled, true);

      const note = createStatusNote("Single-threaded mode") as unknown as FakeControlElement;
      assert.equal(note.tagName, "P");
      assert.equal(note.classList.has("setting-note"), true);
      assert.equal(note.textContent, "Single-threaded mode");
    });
  });

  void it("quantizes integer step > 1 slider inputs cleanly without stepMismatch or range drift", () => {
    withFakeDocument(() => {
      const emitted: number[] = [];
      let fadeSlider: ReturnType<typeof createSliderSetting> | undefined = undefined;
      fadeSlider = createSliderSetting(
        "Fade Duration (ms):",
        { min: 0, max: 2000, step: 50 },
        550,
        next => {
          emitted.push(next);
          fadeSlider?.sync(next);
        },
      );
      const [numberInput, rangeInput] = (
        fadeSlider.element as unknown as FakeControlElement
      ).findAllByTag("input");
      assert.ok(numberInput && rangeInput);

      // Typing a non-multiple of 50 quantizes immediately for the range/store while preserving
      // in-progress text, then snaps the number input cleanly on blur/change.
      numberInput.value = "120";
      numberInput.dispatch("input");
      assert.deepEqual(emitted, [100]);
      assert.equal(rangeInput.value, "100");
      assert.equal(numberInput.value, "120");

      numberInput.dispatch("change");
      assert.deepEqual(emitted, [100]);
      assert.equal(numberInput.value, "100");
      assert.equal(rangeInput.value, "100");

      rangeInput.value = "150";
      rangeInput.dispatch("input");
      assert.deepEqual(emitted, [100, 150]);
      assert.equal(numberInput.value, "150");

      fadeSlider.sync(120);
      assert.equal(numberInput.value, "100");
      assert.equal(rangeInput.value, "100");
      assert.deepEqual(emitted, [100, 150]);
    });
  });

  void it("decouples typed step 1 precision from coarse sliderStep 50 drags and arrow keys", () => {
    withFakeDocument(() => {
      const emitted: number[] = [];
      let fadeSlider: ReturnType<typeof createSliderSetting> | undefined = undefined;
      fadeSlider = createSliderSetting(
        "Fade Duration (ms):",
        { min: 0, max: 2000, step: 1, sliderStep: 50 },
        550,
        next => {
          emitted.push(next);
          fadeSlider?.sync(next);
        },
      );
      const [numberInput, rangeInput] = (
        fadeSlider.element as unknown as FakeControlElement
      ).findAllByTag("input");
      assert.ok(numberInput && rangeInput);
      assert.equal(numberInput.step, "1");
      assert.equal(rangeInput.step, "1");

      // Typing "5" -> "50" -> "500" emits verbatim without ever quantizing down to 0.
      numberInput.value = "5";
      numberInput.dispatch("input");
      numberInput.value = "50";
      numberInput.dispatch("input");
      numberInput.value = "500";
      numberInput.dispatch("input");
      assert.deepEqual(emitted, [5, 50, 500]);

      // Arbitrary integer 120 stays exact on both inputs without stepMismatch or thumb drift.
      numberInput.value = "120";
      numberInput.dispatch("input");
      numberInput.dispatch("change");
      assert.equal(numberInput.value, "120");
      assert.equal(rangeInput.value, "120");

      // ArrowRight/ArrowLeft on the range slider jump cleanly to adjacent 50 ms ticks.
      let prevented = 0;

      const preventDefault = (): void => {
        prevented += 1;
      };

      rangeInput.dispatch("keydown", { key: "ArrowRight", preventDefault });
      assert.equal(numberInput.value, "150");
      assert.equal(rangeInput.value, "150");
      rangeInput.dispatch("keydown", { key: "ArrowLeft", preventDefault });
      assert.equal(numberInput.value, "100");
      assert.equal(rangeInput.value, "100");
      assert.equal(prevented, 2);

      // Modified arrow shortcuts (e.g. browser Back/Forward) must pass through untouched.
      rangeInput.dispatch("keydown", { key: "ArrowLeft", altKey: true, preventDefault });
      rangeInput.dispatch("keydown", { key: "ArrowRight", metaKey: true, preventDefault });
      rangeInput.dispatch("keydown", { key: "ArrowUp", ctrlKey: true, preventDefault });
      assert.equal(numberInput.value, "100");
      assert.equal(rangeInput.value, "100");
      assert.equal(prevented, 2);

      // Dragging the range slider snaps both inputs cleanly to the nearest 50 ms tick.
      rangeInput.value = "118";
      rangeInput.dispatch("input");
      assert.equal(numberInput.value, "100");
      assert.equal(rangeInput.value, "100");

      rangeInput.value = "130";
      rangeInput.dispatch("input");
      assert.equal(numberInput.value, "150");
      assert.equal(rangeInput.value, "150");

      // Explicit "0" emits 0 immediately.
      numberInput.value = "0";
      numberInput.dispatch("input");
      assert.equal(emitted.at(-1), 0);
    });
  });
});
