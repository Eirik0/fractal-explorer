import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { AppStateStore, createInitialAppState } from "../../core_protocol/app_state.ts";
import {
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_SCANLINE,
  SERVER_INIT,
  type ServerInit,
} from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import {
  DEFAULT_OVERLAY_FADE_MS,
  type IndicatorSettings,
} from "../../core_protocol/transport_api.ts";
import { type Viewport } from "../viewport.ts";
import { initializeSettingsController } from "./controller.ts";

type MediaChangeListener = (event: { readonly matches: boolean }) => void;

class FakeMediaQueryList {
  readonly #listeners = new Set<MediaChangeListener>();
  public matches: boolean;

  constructor(matches: boolean) {
    this.matches = matches;
  }

  public addEventListener(
    event: string,
    listener: MediaChangeListener,
    options?: AddEventListenerOptions,
  ): void {
    if (event !== "change") return;
    this.#listeners.add(listener);
    options?.signal?.addEventListener("abort", () => {
      this.#listeners.delete(listener);
    });
  }

  public emitChange(matches: boolean): void {
    this.matches = matches;
    for (const listener of this.#listeners) {
      listener({ matches });
    }
  }
}

class FakeNode {
  public readonly tagName: string;
  public readonly dataset: Record<string, string | undefined> = {};

  public readonly classList = {
    tokens: new Set<string>(),
    add: (...items: string[]): void => {
      for (const item of items) this.classList.tokens.add(item);
    },
    remove: (...items: string[]): void => {
      for (const item of items) this.classList.tokens.delete(item);
    },
    toggle: (item: string, force?: boolean): boolean => {
      const next = force ?? !this.classList.tokens.has(item);
      if (next) this.classList.tokens.add(item);
      else this.classList.tokens.delete(item);
      return next;
    },
    has: (item: string): boolean => this.classList.tokens.has(item),
  };

  public readonly style = {
    setProperty: (): void => {},
    background: "",
    backgroundColor: "",
  };

  public readonly children: (FakeNode | string)[] = [];
  public id = "";
  public type = "";
  public value = "";
  public textContent = "";
  public htmlFor = "";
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

  public append(...nodes: (FakeNode | string)[]): void {
    this.children.push(...nodes);
  }

  public before(): void {}

  public remove(): void {}

  public setAttribute(): void {}

  public scrollIntoView(): void {}

  public addEventListener(): void {}

  public querySelector(selector: string): FakeNode | undefined {
    return this.querySelectorAll(selector)[0];
  }

  public querySelectorAll(selector: string): FakeNode[] {
    const out: FakeNode[] = [];
    for (const child of this.children) {
      if (typeof child === "string") continue;
      if (
        (selector.startsWith("#") && child.id === selector.slice(1))
        || (selector.startsWith(".") && child.classList.has(selector.slice(1)))
      ) {
        out.push(child);
      }
      out.push(...child.querySelectorAll(selector));
    }
    return out;
  }

  public findAllByTag(tag: string): FakeNode[] {
    const target = tag.toUpperCase();
    const out: FakeNode[] = [];
    for (const child of this.children) {
      if (typeof child === "string") continue;
      if (child.tagName === target) out.push(child);
      out.push(...child.findAllByTag(target));
    }
    return out;
  }
}

interface ControllerTestHarness {
  readonly store: AppStateStore;
  readonly emittedIndicators: readonly IndicatorSettings[];
  readonly reducedMotionQuery: FakeMediaQueryList;
  readonly overlayCheckboxes: readonly FakeNode[];
  readonly dispose: () => void;
}

const SAMPLE_INIT: ServerInit = {
  type: SERVER_INIT,
  threads: { maxThreads: 4, threadCount: 3 },
  fractal: { fractal: FRACTAL_MANDELBROT },
  maxIterations: 256,
  strategy: RENDER_STRATEGY_SCANLINE,
  passMask: 32,
  palette: [{ r: 10, g: 20, b: 30, steps: 16 }],
};

function withControllerHarness(
  reducedMotion: boolean,
  run: (harness: ControllerTestHarness) => void,
): void {
  const root = new FakeNode("body");
  const settingsButton = new FakeNode("button");
  settingsButton.id = "settings-button";
  const resetButton = new FakeNode("button");
  resetButton.id = "reset-view-button";
  const pane = new FakeNode("div");
  pane.id = "settings-pane";
  for (const id of [
    "panel-theme-settings",
    "display-settings",
    "fractal-settings",
    "render-settings",
    "overlay-settings",
    "palette-overview",
    "color-editor",
    "color-editor-controls",
  ]) {
    const section = new FakeNode("div");
    section.id = id;
    pane.append(section);
  }
  root.append(settingsButton, resetButton, pane);

  const reducedMotionQuery = new FakeMediaQueryList(reducedMotion);
  const previousDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  const previousMatchMedia = Object.getOwnPropertyDescriptor(globalThis, "matchMedia");
  Object.defineProperty(globalThis, "document", {
    configurable: true,
    writable: true,
    value: {
      documentElement: new FakeNode("html"),
      createElement: (tag: string): FakeNode => new FakeNode(tag),
      querySelector: (selector: string): FakeNode | undefined => root.querySelector(selector),
      querySelectorAll: (selector: string): FakeNode[] => root.querySelectorAll(selector),
    },
  });
  Object.defineProperty(globalThis, "matchMedia", {
    configurable: true,
    writable: true,
    value: (query: string) =>
      query === "(prefers-reduced-motion: reduce)"
        ? reducedMotionQuery
        : new FakeMediaQueryList(false),
  });

  const store = new AppStateStore(createInitialAppState(SAMPLE_INIT));
  const emittedIndicators: IndicatorSettings[] = [];
  const transport: RenderTransport = {
    sendClientMessage: () => {},
    sendOverlayResize: () => {},
    sendIndicatorSettings: settings => {
      emittedIndicators.push(settings);
    },
  };
  const fakeViewport = { setHighDpi: (): void => {} } as unknown as Viewport;
  const dispose = initializeSettingsController(store, transport, fakeViewport);
  const overlaySection = root.querySelector("#overlay-settings");
  assert.ok(overlaySection);
  const overlayCheckboxes = overlaySection
    .findAllByTag("input")
    .filter(input => input.type === "checkbox");

  try {
    run({ store, emittedIndicators, reducedMotionQuery, overlayCheckboxes, dispose });
  } finally {
    dispose();
    if (previousDocument) Object.defineProperty(globalThis, "document", previousDocument);
    else Reflect.deleteProperty(globalThis, "document");
    if (previousMatchMedia) Object.defineProperty(globalThis, "matchMedia", previousMatchMedia);
    else Reflect.deleteProperty(globalThis, "matchMedia");
  }
}

void describe("initializeSettingsController reduced-motion and overlay fade sync", () => {
  void it("initializes fadeDurationMs to 0 under reduced motion and disables only fade-dependent checkboxes", () => {
    withControllerHarness(true, ({ store, emittedIndicators, overlayCheckboxes }) => {
      assert.equal(store.getSnapshot().indicators.fadeDurationMs, 0);
      assert.equal(emittedIndicators.length, 1);
      assert.equal(emittedIndicators[0]?.fadeDurationMs, 0);

      // Order: renderIndicator, cursorTrails, activeRegions, splitIndicator, completionIndicator.
      assert.deepEqual(
        overlayCheckboxes.map(box => box.disabled),
        [false, true, false, true, true],
      );
      // Saved boolean preferences remain intact while disabled at 0 ms.
      assert.deepEqual(
        overlayCheckboxes.map(box => box.checked),
        [true, false, false, true, true],
      );

      // Raising fadeDurationMs re-enables the 3 fade-dependent checkboxes with saved checks intact.
      store.setIndicators({ fadeDurationMs: 250 });
      assert.deepEqual(
        overlayCheckboxes.map(box => box.disabled),
        [false, false, false, false, false],
      );
      assert.deepEqual(
        overlayCheckboxes.map(box => box.checked),
        [true, false, false, true, true],
      );
    });
  });

  void it("subscribes live to prefers-reduced-motion changes, preserves manual values, and detaches on dispose", () => {
    withControllerHarness(
      false,
      ({ store, emittedIndicators, reducedMotionQuery, overlayCheckboxes, dispose }) => {
        assert.equal(store.getSnapshot().indicators.fadeDurationMs, DEFAULT_OVERLAY_FADE_MS);
        assert.equal(emittedIndicators.length, 0);
        assert.deepEqual(
          overlayCheckboxes.map(box => box.disabled),
          [false, false, false, false, false],
        );

        // Enabling reduced motion mid-session drops fadeDurationMs to 0 and disables fade toggles.
        reducedMotionQuery.emitChange(true);
        assert.equal(store.getSnapshot().indicators.fadeDurationMs, 0);
        assert.equal(emittedIndicators.at(-1)?.fadeDurationMs, 0);
        assert.deepEqual(
          overlayCheckboxes.map(box => box.disabled),
          [false, true, false, true, true],
        );

        // Disabling reduced motion restores the prior fade duration and re-enables fade toggles.
        reducedMotionQuery.emitChange(false);
        assert.equal(store.getSnapshot().indicators.fadeDurationMs, DEFAULT_OVERLAY_FADE_MS);
        assert.deepEqual(
          overlayCheckboxes.map(box => box.disabled),
          [false, false, false, false, false],
        );

        // A user's custom fade duration round-trips cleanly across reduced-motion ON -> OFF.
        store.setIndicators({ fadeDurationMs: 1_200 });
        reducedMotionQuery.emitChange(true);
        assert.equal(store.getSnapshot().indicators.fadeDurationMs, 0);
        reducedMotionQuery.emitChange(false);
        assert.equal(store.getSnapshot().indicators.fadeDurationMs, 1_200);

        // After dispose(), MediaQueryList change events are detached.
        dispose();
        reducedMotionQuery.emitChange(true);
        assert.equal(store.getSnapshot().indicators.fadeDurationMs, 1_200);
      },
    );
  });
});
