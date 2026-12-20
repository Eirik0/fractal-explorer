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

function runControllerInit(reducedMotion: boolean): {
  readonly fadeDurationMs: number;
  readonly emittedIndicators: readonly IndicatorSettings[];
} {
  const root = new FakeNode("body");
  const settingsBtn = new FakeNode("button");
  settingsBtn.id = "settings-button";
  const resetBtn = new FakeNode("button");
  resetBtn.id = "reset-view-button";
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
  root.append(settingsBtn, resetBtn, pane);

  const prevDoc = Object.getOwnPropertyDescriptor(globalThis, "document");
  const prevMatchMedia = Object.getOwnPropertyDescriptor(globalThis, "matchMedia");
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
    value: (query: string) => ({
      matches: query === "(prefers-reduced-motion: reduce)" && reducedMotion,
    }),
  });

  try {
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
    const fadeDurationMs = store.getSnapshot().indicators.fadeDurationMs;
    dispose();
    return { fadeDurationMs, emittedIndicators };
  } finally {
    if (prevDoc) Object.defineProperty(globalThis, "document", prevDoc);
    else Reflect.deleteProperty(globalThis, "document");
    if (prevMatchMedia) Object.defineProperty(globalThis, "matchMedia", prevMatchMedia);
    else Reflect.deleteProperty(globalThis, "matchMedia");
  }
}

void describe("initializeSettingsController reduced-motion defaults", () => {
  void it("initializes fadeDurationMs to 0 and dispatches indicator settings under prefers-reduced-motion", () => {
    const reduced = runControllerInit(true);
    assert.equal(reduced.fadeDurationMs, 0);
    assert.equal(reduced.emittedIndicators.length, 1);
    assert.equal(reduced.emittedIndicators[0]?.fadeDurationMs, 0);

    const normal = runControllerInit(false);
    assert.equal(normal.fadeDurationMs, DEFAULT_OVERLAY_FADE_MS);
    assert.equal(normal.emittedIndicators.length, 0);
  });
});
