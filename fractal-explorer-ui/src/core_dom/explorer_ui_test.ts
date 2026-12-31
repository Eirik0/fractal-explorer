import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { AppStateStore, createInitialAppState } from "../core_protocol/app_state.ts";
import {
  CLIENT_FRACTAL_SETTINGS,
  CLIENT_RESET_VIEW,
  CLIENT_RESIZE,
  CLIENT_SET_VIEW,
  type ClientMessage,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_SCANLINE,
  SERVER_INIT,
  type ServerInit,
} from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { type OverlayResize } from "../core_protocol/transport_api.ts";
import { type ExplorerUiHandle, mountExplorerUi } from "./explorer_ui.ts";
import { formatRenderStatus } from "./hud/render_status_format.ts";

type GenericListener = (event: unknown) => void;

class FakeMediaQueryList {
  public readonly matches: boolean;

  constructor(matches = false) {
    this.matches = matches;
  }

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
    contains: (item: string): boolean => this.classList.tokens.has(item),
  };

  public readonly style = {
    setProperty: (): void => {},
    background: "",
    backgroundColor: "",
  };

  public readonly listeners = new Map<string, Set<GenericListener>>();
  public parent: FakeDomNode | undefined = undefined;
  public id = "";
  public type = "";
  public value = "";
  public textContent = "";
  public title = "";
  public htmlFor = "";
  public min = "";
  public max = "";
  public step = "";
  public ariaLabel = "";
  public alt = "";
  public decoding = "";
  public inputMode = "";
  public autocomplete = "";
  public width = 0;
  public height = 0;
  public tabIndex = 0;
  public checked = false;
  public disabled = false;
  public selected = false;
  public draggable = false;
  public spellcheck = false;
  public open = false;
  public scrollTop = 0;
  public focusCount = 0;

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public append(...nodes: (FakeDomNode | string)[]): void {
    for (const node of nodes) {
      if (node instanceof FakeDomNode) node.parent = this;
      this.children.push(node);
    }
  }

  public replaceChildren(...nodes: (FakeDomNode | string)[]): void {
    for (const child of this.children) {
      if (child instanceof FakeDomNode) child.parent = undefined;
    }
    this.children.length = 0;
    this.append(...nodes);
  }

  public before(...nodes: (FakeDomNode | string)[]): void {
    for (const node of nodes) {
      if (node instanceof FakeDomNode) node.parent = this;
    }
    this.children.unshift(...nodes);
  }

  public after(...nodes: (FakeDomNode | string)[]): void {
    const target = this.parent ?? this;
    for (const node of nodes) {
      if (node instanceof FakeDomNode) node.parent = target;
      target.children.push(node);
    }
  }

  public remove(): void {
    if (!this.parent) return;
    const index = this.parent.children.indexOf(this);
    if (index >= 0) this.parent.children.splice(index, 1);
    this.parent = undefined;
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public getAttribute(name: string): string | undefined {
    return this.attributes.get(name);
  }

  public removeAttribute(name: string): void {
    this.attributes.delete(name);
  }

  public showModal(): void {
    this.open = true;
  }

  public close(): void {
    if (!this.open) return;
    this.open = false;
    this.dispatch("close");
  }

  public focus(): void {
    this.focusCount += 1;
  }

  public blur(): void {}

  public contains(node: unknown): boolean {
    if (node === this) return true;
    for (const child of this.children) {
      if (child instanceof FakeDomNode && child.contains(node)) return true;
    }
    return false;
  }

  public scrollIntoView(): void {}

  public closest(): FakeDomNode | undefined {
    return undefined;
  }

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
        || child.tagName === selector.toUpperCase()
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
  presets: [
    {
      id: "seahorse_valley",
      name: "Seahorse Valley",
      subtitle: "Cusp spirals",
      fractal: { fractal: FRACTAL_MANDELBROT },
      view: { centerX: -0.745_428, centerY: 0.113_009, span: 6.0e-4, rotation: 0 },
    },
    {
      id: "julia_spiral_galaxy",
      name: "Spiral Galaxy",
      subtitle: "c = -0.8 + 0.156i",
      fractal: { fractal: FRACTAL_JULIA, cx: -0.8, cy: 0.156 },
      view: { centerX: 0, centerY: 0, span: 3.2, rotation: 0 },
    },
  ],
};

interface ExplorerUiFixture {
  readonly body: FakeDomNode;
  readonly stage: FakeDomNode;
  readonly settingsButton: FakeDomNode;
  readonly presetsButton: FakeDomNode;
  readonly diagnosticsButton: FakeDomNode;
  readonly settingsPane: FakeDomNode;
  readonly resetButton: FakeDomNode;
  readonly helpButton: FakeDomNode;
  readonly globalListeners: ReadonlyMap<string, ReadonlySet<GenericListener>>;
  readonly dispatchGlobalKeyDown: (key: string) => void;
  readonly restoreGlobals: () => void;
}

function createExplorerUiFixture(): ExplorerUiFixture {
  const body = new FakeDomNode("body");
  const stage = new FakeDomNode("div");
  stage.id = "viewport-stage";
  const settingsButton = new FakeDomNode("button");
  settingsButton.id = "settings-button";
  const presetsButton = new FakeDomNode("button");
  presetsButton.id = "presets-button";
  const diagnosticsButton = new FakeDomNode("button");
  diagnosticsButton.id = "diagnostics-button";
  const resetButton = new FakeDomNode("button");
  resetButton.id = "reset-view-button";
  const helpButton = new FakeDomNode("button");
  helpButton.id = "help-button";
  const settingsPane = new FakeDomNode("div");
  settingsPane.id = "settings-pane";
  settingsPane.classList.add("hidden");
  const fractalTabButton = new FakeDomNode("button");
  fractalTabButton.classList.add("tab-button", "active");
  fractalTabButton.setAttribute("aria-controls", "fractal-tab");
  const fractalTab = new FakeDomNode("div");
  fractalTab.id = "fractal-tab";
  fractalTab.classList.add("tab-content");
  for (const sectionId of [
    "panel-theme-settings",
    "display-settings",
    "fractal-settings",
    "fractal-parameters",
    "render-settings",
    "overlay-live-settings",
    "overlay-fade-settings",
    "overlay-style-settings",
    "palette-overview",
    "color-editor",
    "color-editor-controls",
  ]) {
    const section = new FakeDomNode("fieldset");
    section.id = sectionId;
    fractalTab.append(section);
  }
  settingsPane.append(fractalTabButton, fractalTab);
  body.append(
    stage,
    settingsButton,
    presetsButton,
    diagnosticsButton,
    resetButton,
    helpButton,
    settingsPane,
  );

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
  overrideGlobal("matchMedia", () => new FakeMediaQueryList(false));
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
  const fakeDocument = {
    body,
    documentElement: new FakeDomNode("html"),
    activeElement: stage,
    createElement: (tag: string): FakeDomNode => new FakeDomNode(tag),
    querySelector: (selector: string): FakeDomNode | undefined => body.querySelector(selector),
    querySelectorAll: (selector: string): FakeDomNode[] => body.querySelectorAll(selector),
  };
  Object.defineProperty(fakeDocument, "createElementNS", {
    value: (_namespace: string, tag: string): FakeDomNode => new FakeDomNode(tag),
  });
  overrideGlobal("document", fakeDocument);

  return {
    body,
    stage,
    settingsButton,
    presetsButton,
    diagnosticsButton,
    settingsPane,
    resetButton,
    helpButton,
    globalListeners,
    dispatchGlobalKeyDown: (key: string): void => {
      let prevented = false;
      const event = {
        key,
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: stage,
        get defaultPrevented(): boolean {
          return prevented;
        },
        preventDefault: (): void => {
          prevented = true;
        },
      };
      for (const listener of globalListeners.get("keydown") ?? []) {
        listener(event);
      }
    },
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

function assertDiagnosticsPanelFlow(
  fixture: ExplorerUiFixture,
  presetsPanel: FakeDomNode,
  explorerUi: ExplorerUiHandle,
): void {
  const diagnosticsPanel = fixture.body.querySelector("#diagnostics-panel");
  assert.ok(diagnosticsPanel);
  assert.equal(diagnosticsPanel.classList.has("hidden"), true);
  fixture.dispatchGlobalKeyDown("d");
  assert.equal(presetsPanel.classList.has("hidden"), true);
  assert.equal(diagnosticsPanel.classList.has("hidden"), false);
  assert.equal(fixture.diagnosticsButton.attributes.get("aria-expanded"), "true");
  assert.equal(
    diagnosticsPanel.querySelector(".diagnostics-center")?.textContent,
    "-0.600 + 0.000i",
  );
  assert.equal(
    diagnosticsPanel.querySelector(".diagnostics-resolution")?.textContent,
    "1000 × 1000",
  );
  explorerUi.setRenderStatus(
    formatRenderStatus({
      progress: {
        phase: "progress",
        active: true,
        passIndex: 6,
        completedPasses: 0b11_1111,
        enabledPasses: 0b111_1111,
        passProgress: [255, 255, 255, 255, 255, 255, 128, 0, 0, 0, 0, 0, 0],
      },
      viewport: {
        pose: { centerX: 0, centerY: -1.25, scaleInv: 3.2 / 800, rotation: 0.35 },
        width: 800,
        height: 600,
      },
    }),
  );
  assert.equal(
    diagnosticsPanel.querySelector(".diagnostics-center")?.textContent,
    "0.000 - 1.250i",
  );
  assert.equal(diagnosticsPanel.querySelector(".diagnostics-resolution")?.textContent, "800 × 600");
  const diagnosticsBody = diagnosticsPanel.querySelector(".diagnostics-body");
  assert.ok(diagnosticsBody);
  diagnosticsBody.scrollTop = 84;
  fixture.dispatchGlobalKeyDown("d");
  assert.equal(diagnosticsPanel.classList.has("hidden"), true);
  diagnosticsBody.scrollTop = 0;
  fixture.diagnosticsButton.dispatch("click");
  assert.equal(diagnosticsPanel.classList.has("hidden"), false);
  assert.equal(diagnosticsBody.scrollTop, 84);
}

void describe("mountExplorerUi", () => {
  void it("mounts viewport, HUD surfaces, shortcuts dialog, and tears down cleanly", () => {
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
      const toasts: string[] = [];
      const explorerUi = mountExplorerUi({
        store,
        transport,
        viewportStage: fixture.stage as unknown as HTMLElement,
        showToast: text => {
          toasts.push(text);
        },
        presets: SAMPLE_INIT.presets,
        maxPixels: 480_000,
        threadsNotice: "Single-threaded fallback",
      });
      explorerUi.setRenderStatus(
        formatRenderStatus({
          progress: {
            phase: "progress",
            active: false,
            passIndex: 6,
            completedPasses: 0b111_1111,
            enabledPasses: 0b111_1111,
            passProgress: [255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0],
          },
          viewport: {
            pose: { centerX: -0.6, centerY: 0, scaleInv: 3.1 / 1_000, rotation: 0 },
            width: 1_000,
            height: 1_000,
          },
        }),
      );

      assert.equal(overlayResizes.length, 1);
      assert.deepEqual(messages[0], { type: CLIENT_RESIZE, width: 800, height: 600 });

      fixture.settingsButton.dispatch("click");
      assert.equal(fixture.settingsPane.classList.has("hidden"), false);
      assert.equal(fixture.settingsButton.attributes.get("aria-expanded"), "true");
      assert.equal(fixture.body.classList.has("hud-panel-open"), true);
      const activeSettingsTab = fixture.settingsPane.querySelector(".tab-content");
      assert.ok(activeSettingsTab);
      activeSettingsTab.scrollTop = 132;
      fixture.dispatchGlobalKeyDown("Escape");
      assert.equal(fixture.settingsPane.classList.has("hidden"), true);
      assert.equal(fixture.body.classList.has("hud-panel-open"), false);
      assert.equal(fixture.settingsButton.focusCount, 1);

      // Reopening settings restores the active tab-content scrollTop after display: none resets it.
      activeSettingsTab.scrollTop = 0;
      fixture.settingsButton.dispatch("click");
      assert.equal(activeSettingsTab.scrollTop, 132);
      fixture.dispatchGlobalKeyDown("Escape");
      assert.equal(fixture.settingsPane.classList.has("hidden"), true);
      assert.equal(fixture.settingsButton.focusCount, 2);

      fixture.resetButton.dispatch("click");
      assert.deepEqual(messages[1], { type: CLIENT_RESET_VIEW });
      assert.equal(toasts.at(-1), "View reset");

      const fractalSelect = fixture.settingsPane
        .querySelector("#fractal-settings")
        ?.querySelector("select");
      assert.ok(fractalSelect);
      fractalSelect.value = FRACTAL_JULIA;
      fractalSelect.dispatch("change");
      assert.equal(messages[2]?.type, CLIENT_FRACTAL_SETTINGS);
      assert.deepEqual(messages[3], { type: CLIENT_RESET_VIEW });

      const dialog = fixture.body.querySelector("#shortcuts-dialog");
      assert.ok(dialog);
      assert.equal(dialog.open, false);

      // Pressing ? toggles the shortcuts modal open and suppresses canvas reset while open.
      const messagesBeforeModal = messages.length;
      fixture.dispatchGlobalKeyDown("?");
      assert.equal(dialog.open, true);
      assert.equal(fixture.helpButton.attributes.get("aria-expanded"), "true");
      fixture.dispatchGlobalKeyDown("r");
      assert.equal(messages.length, messagesBeforeModal);

      // Pressing ? again closes the dialog and restores focus to #viewport-stage.
      fixture.dispatchGlobalKeyDown("?");
      assert.equal(dialog.open, false);
      assert.equal(fixture.stage.focusCount, 1);

      // Opening presets via P toggles the gallery panel, stays open on preset click, and closes on Escape.
      const presetsPanel = fixture.body.querySelector("#presets-panel");
      assert.ok(presetsPanel);
      assert.equal(presetsPanel.classList.has("hidden"), true);
      fixture.dispatchGlobalKeyDown("p");
      assert.equal(presetsPanel.classList.has("hidden"), false);
      assert.equal(fixture.presetsButton.attributes.get("aria-expanded"), "true");

      const firstPresetCard = presetsPanel.querySelector(".preset-card");
      assert.ok(firstPresetCard);
      firstPresetCard.dispatch("click");
      assert.equal(presetsPanel.classList.has("hidden"), false);
      assert.equal(toasts.at(-1), "Preset: Seahorse Valley");
      assert.deepEqual(messages.at(-1), {
        type: CLIENT_SET_VIEW,
        centerX: -0.745_428,
        centerY: 0.113_009,
        span: 6.0e-4,
        rotation: 0,
      });

      fixture.dispatchGlobalKeyDown("Escape");
      assert.equal(presetsPanel.classList.has("hidden"), true);
      assert.equal(fixture.presetsButton.focusCount, 1);

      // Preset gallery stays open on preset click (both desktop and mobile bottom peek-sheet),
      // and closing/reopening restores the user's previous grid scroll position.
      const presetGrid = presetsPanel.querySelector(".preset-grid");
      assert.ok(presetGrid);
      fixture.presetsButton.dispatch("click");
      assert.equal(presetsPanel.classList.has("hidden"), false);
      assert.equal(fixture.body.classList.has("hud-panel-open"), true);
      presetGrid.scrollTop = 215;
      firstPresetCard.dispatch("click");
      assert.equal(presetsPanel.classList.has("hidden"), false);
      fixture.dispatchGlobalKeyDown("Escape");
      assert.equal(presetsPanel.classList.has("hidden"), true);
      assert.equal(fixture.body.classList.has("hud-panel-open"), false);
      assert.equal(fixture.presetsButton.focusCount, 2);

      presetGrid.scrollTop = 0;
      fixture.presetsButton.dispatch("click");
      assert.equal(presetsPanel.classList.has("hidden"), false);
      assert.equal(presetGrid.scrollTop, 215);

      assertDiagnosticsPanelFlow(fixture, presetsPanel, explorerUi);

      explorerUi.dispose();

      assert.equal(fixture.body.classList.has("hud-panel-open"), false);

      assert.equal(fixture.globalListeners.get("keydown")?.size ?? 0, 0);
      assert.equal(fixture.globalListeners.get("resize")?.size ?? 0, 0);
      assert.equal(fixture.stage.listeners.get("pointerdown")?.size ?? 0, 0);
    } finally {
      fixture.restoreGlobals();
    }
  });
});
