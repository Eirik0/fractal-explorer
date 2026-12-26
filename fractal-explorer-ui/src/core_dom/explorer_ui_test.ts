import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { AppStateStore, createInitialAppState } from "../core_protocol/app_state.ts";
import {
  CLIENT_RESET_VIEW,
  CLIENT_RESIZE,
  type ClientMessage,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_SCANLINE,
  SERVER_INIT,
  type ServerInit,
} from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { type OverlayResize } from "../core_protocol/transport_api.ts";
import { mountExplorerUi } from "./explorer_ui.ts";

type GenericListener = (event: unknown) => void;

class FakeMediaQueryList {
  public readonly matches = false;

  public addEventListener(): void {}
}

class FakeDomNode {
  public readonly tagName: string;
  public readonly dataset: Record<string, string | undefined> = {};
  public readonly children: (FakeDomNode | string)[] = [];
  public readonly attributes = new Map<string, string>();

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

  public readonly listeners = new Map<string, Set<GenericListener>>();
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

  public append(...nodes: (FakeDomNode | string)[]): void {
    this.children.push(...nodes);
  }

  public before(...nodes: (FakeDomNode | string)[]): void {
    this.children.unshift(...nodes);
  }

  public remove(): void {}

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public scrollIntoView(): void {}

  public getBoundingClientRect(): {
    readonly left: number;
    readonly top: number;
    readonly width: number;
    readonly height: number;
  } {
    return { left: 0, top: 0, width: 800, height: 600 };
  }

  public addEventListener(
    eventType: string,
    listener: GenericListener,
    options?: AddEventListenerOptions,
  ): void {
    const bucket = this.listeners.get(eventType) ?? new Set<GenericListener>();
    bucket.add(listener);
    this.listeners.set(eventType, bucket);
    options?.signal?.addEventListener("abort", () => {
      bucket.delete(listener);
    });
  }

  public dispatch(eventType: string, event: unknown = {}): void {
    for (const listener of this.listeners.get(eventType) ?? []) {
      listener(event);
    }
  }

  public querySelector(selector: string): FakeDomNode | undefined {
    return this.querySelectorAll(selector)[0];
  }

  public querySelectorAll(selector: string): FakeDomNode[] {
    const matches: FakeDomNode[] = [];
    for (const child of this.children) {
      if (typeof child === "string") continue;
      if (
        (selector.startsWith("#") && child.id === selector.slice(1))
        || (selector.startsWith(".") && child.classList.has(selector.slice(1)))
      ) {
        matches.push(child);
      }
      matches.push(...child.querySelectorAll(selector));
    }
    return matches;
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

interface ExplorerUiFixture {
  readonly stage: FakeDomNode;
  readonly resetButton: FakeDomNode;
  readonly globalListeners: ReadonlyMap<string, ReadonlySet<GenericListener>>;
  readonly restoreGlobals: () => void;
}

function createExplorerUiFixture(): ExplorerUiFixture {
  const body = new FakeDomNode("body");
  const stage = new FakeDomNode("div");
  stage.id = "viewport-stage";
  const settingsButton = new FakeDomNode("button");
  settingsButton.id = "settings-button";
  const resetButton = new FakeDomNode("button");
  resetButton.id = "reset-view-button";
  const settingsPane = new FakeDomNode("div");
  settingsPane.id = "settings-pane";
  settingsPane.classList.add("hidden");
  for (const sectionId of [
    "panel-theme-settings",
    "display-settings",
    "fractal-settings",
    "render-settings",
    "overlay-settings",
    "overlay-fade-settings",
    "palette-overview",
    "color-editor",
    "color-editor-controls",
  ]) {
    const section = new FakeDomNode("fieldset");
    section.id = sectionId;
    settingsPane.append(section);
  }
  body.append(stage, settingsButton, resetButton, settingsPane);

  const globalListeners = new Map<string, Set<GenericListener>>();
  const savedGlobals = new Map<string, PropertyDescriptor | undefined>();

  const overrideGlobal = (name: string, value: unknown): void => {
    savedGlobals.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, {
      configurable: true,
      writable: true,
      value,
    });
  };

  overrideGlobal("innerWidth", 800);
  overrideGlobal("innerHeight", 600);
  overrideGlobal("devicePixelRatio", 2);
  overrideGlobal("Element", FakeDomNode);
  overrideGlobal("HTMLElement", FakeDomNode);
  overrideGlobal("matchMedia", () => new FakeMediaQueryList());
  overrideGlobal(
    "addEventListener",
    (eventType: string, listener: GenericListener, options?: AddEventListenerOptions): void => {
      const bucket = globalListeners.get(eventType) ?? new Set<GenericListener>();
      bucket.add(listener);
      globalListeners.set(eventType, bucket);
      options?.signal?.addEventListener("abort", () => {
        bucket.delete(listener);
      });
    },
  );
  overrideGlobal("document", {
    documentElement: new FakeDomNode("html"),
    createElement: (tag: string): FakeDomNode => new FakeDomNode(tag),
    querySelector: (selector: string): FakeDomNode | undefined => body.querySelector(selector),
    querySelectorAll: (selector: string): FakeDomNode[] => body.querySelectorAll(selector),
  });

  return {
    stage,
    resetButton,
    globalListeners,
    restoreGlobals: (): void => {
      for (const [name, descriptor] of savedGlobals) {
        if (descriptor) {
          Object.defineProperty(globalThis, name, descriptor);
        } else {
          Reflect.deleteProperty(globalThis, name);
        }
      }
    },
  };
}

void describe("mountExplorerUi", () => {
  void it("mounts viewport, pointer, keyboard, and settings controllers and tears down cleanly", () => {
    const fixture = createExplorerUiFixture();
    const messages: ClientMessage[] = [];
    const overlayResizes: OverlayResize[] = [];
    const transport: RenderTransport = {
      sendClientMessage: message => {
        messages.push(message);
      },
      sendOverlayResize: resize => {
        overlayResizes.push(resize);
      },
      sendIndicatorSettings: () => {},
    };

    try {
      const store = new AppStateStore(createInitialAppState(SAMPLE_INIT));
      const dispose = mountExplorerUi({
        store,
        transport,
        viewportStage: fixture.stage as unknown as HTMLElement,
        maxPixels: 480_000,
        threadsNotice: "Single-threaded fallback",
      });

      assert.equal(overlayResizes.length, 1);
      assert.deepEqual(messages[0], { type: CLIENT_RESIZE, width: 800, height: 600 });

      fixture.resetButton.dispatch("click");
      assert.deepEqual(messages[1], { type: CLIENT_RESET_VIEW });

      const keydownListeners = fixture.globalListeners.get("keydown");
      assert.ok(keydownListeners && keydownListeners.size >= 2);

      dispose();

      assert.equal(fixture.globalListeners.get("keydown")?.size ?? 0, 0);
      assert.equal(fixture.globalListeners.get("resize")?.size ?? 0, 0);
      assert.equal(fixture.stage.listeners.get("pointerdown")?.size ?? 0, 0);
    } finally {
      fixture.restoreGlobals();
    }
  });
});
