import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { AppStateStore, createInitialAppState } from "../core_protocol/app_state.ts";
import {
  type ClientMessage,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_SCANLINE,
  SERVER_INIT,
  type ServerInit,
} from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { createExplorerHudShell } from "./hud_shell.ts";

type GenericListener = (event: unknown) => void;

class FakeDomNode {
  public readonly tagName: string;
  public readonly dataset: Record<string, string | undefined> = {};
  public readonly children: (FakeDomNode | string)[] = [];
  public readonly attributes = new Map<string, string>();
  public readonly styles = new Map<string, string>();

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
    setProperty: (name: string, value: string): void => {
      this.styles.set(name, value);
    },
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
    const target = this.parent ?? this;
    const index = target.children.indexOf(this);
    const insertAt = index >= 0 ? index : 0;
    for (const node of nodes) {
      if (node instanceof FakeDomNode) node.parent = target;
    }
    target.children.splice(insertAt, 0, ...nodes);
  }

  public after(...nodes: (FakeDomNode | string)[]): void {
    const target = this.parent ?? this;
    const index = target.children.indexOf(this);
    const insertAt = index >= 0 ? index + 1 : target.children.length;
    for (const node of nodes) {
      if (node instanceof FakeDomNode) node.parent = target;
    }
    target.children.splice(insertAt, 0, ...nodes);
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

  public focus(): void {}

  public blur(): void {}

  public scrollIntoView(): void {}

  public contains(node: unknown): boolean {
    if (node === this) return true;
    for (const child of this.children) {
      if (child instanceof FakeDomNode && child.contains(node)) return true;
    }
    return false;
  }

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
  threads: { maxThreads: 4, threadCount: 2 },
  fractal: { fractal: FRACTAL_MANDELBROT },
  maxIterations: 256,
  strategy: RENDER_STRATEGY_SCANLINE,
  passMask: 32,
  palette: [{ r: 10, g: 20, b: 30, steps: 16 }],
  presets: [],
};

interface ShellFixture {
  readonly body: FakeDomNode;
  readonly stage: FakeDomNode;
  readonly diagnosticsButton: FakeDomNode;
  readonly resetButton: FakeDomNode;
  readonly restore: () => void;
}

function createShellFixture(): ShellFixture {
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

  const saved = new Map<string, PropertyDescriptor | undefined>();

  const override = (name: string, value: unknown): void => {
    saved.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
  };

  override("innerWidth", 800);
  override("innerHeight", 600);
  override("devicePixelRatio", 1);
  override("Element", FakeDomNode);
  override("HTMLElement", FakeDomNode);
  override("matchMedia", () => ({ matches: false, addEventListener: (): void => {} }));
  override("addEventListener", (): void => {});
  const fakeDocument = {
    body,
    documentElement: new FakeDomNode("html"),
    activeElement: stage,
    visibilityState: "visible",
    addEventListener: (): void => {},
    createElement: (tag: string): FakeDomNode => new FakeDomNode(tag),
    querySelector: (selector: string): FakeDomNode | undefined => body.querySelector(selector),
    querySelectorAll: (selector: string): FakeDomNode[] => body.querySelectorAll(selector),
  };
  Object.defineProperty(fakeDocument, "createElementNS", {
    value: (_namespace: string, tag: string): FakeDomNode => new FakeDomNode(tag),
  });
  override("document", fakeDocument);

  return {
    body,
    stage,
    diagnosticsButton,
    resetButton,
    restore: (): void => {
      for (const [name, descriptor] of saved) {
        if (descriptor) Object.defineProperty(globalThis, name, descriptor);
        else Reflect.deleteProperty(globalThis, name);
      }
    },
  };
}

void describe("createExplorerHudShell", () => {
  void it("anchors status bar pre-init, fans out render status and toasts after mount, and disposes cleanly", () => {
    const fixture = createShellFixture();
    const sent: ClientMessage[] = [];
    const transport: RenderTransport = {
      sendClientMessage: message => {
        sent.push(message);
      },
      sendOverlayResize: () => {},
      sendIndicatorSettings: () => {},
    };
    let actionClicks = 0;

    try {
      const shell = createExplorerHudShell({
        onActionClick: () => {
          actionClicks += 1;
        },
      });
      const statusRoot = fixture.body.querySelector(".status-bar-root");
      const settingsPane = fixture.body.querySelector("#settings-pane");
      assert.ok(statusRoot && settingsPane);
      assert.ok(
        fixture.body.children.indexOf(statusRoot) < fixture.body.children.indexOf(settingsPane),
      );

      // Pre-init action notice and dismissible notice route through the anchored StatusBarDom.
      shell.actionNotice.show("Disconnected", "Reconnect");
      const actionButton = statusRoot.querySelector(".status-bar-action");
      assert.ok(actionButton);
      actionButton.dispatch("click");
      assert.equal(actionClicks, 1);
      shell.actionNotice.hide();
      shell.showDismissibleNotice("Single-threaded fallback");
      assert.equal(
        statusRoot.querySelector(".status-bar-notice-text")?.textContent,
        "Single-threaded fallback",
      );

      const store = new AppStateStore(createInitialAppState(SAMPLE_INIT));
      shell.mountExplorer({
        store,
        transport,
        viewportStage: fixture.stage as unknown as HTMLElement,
        presets: SAMPLE_INIT.presets,
      });
      assert.throws(() => {
        shell.mountExplorer({
          store,
          transport,
          viewportStage: fixture.stage as unknown as HTMLElement,
          presets: SAMPLE_INIT.presets,
        });
      }, /already mounted/u);

      // Single setRenderStatus fans out to both StatusBarDom and DiagnosticsPanelDom (flushed on open).
      shell.setRenderStatus({
        progress: {
          phase: "progress",
          active: true,
          passIndex: 6,
          completedPasses: 0b11_1111,
          enabledPasses: 0b111_1111,
          passProgress: [255, 255, 255, 255, 255, 255, 128, 0, 0, 0, 0, 0, 0],
        },
        viewport: {
          pose: { centerX: -0.6, centerY: 0, scaleInv: 3.1 / 1_000, rotation: 0 },
          width: 1_000,
          height: 1_000,
        },
      });
      assert.equal(statusRoot.querySelector(".status-bar-meter")?.classList.has("hidden"), false);

      const diagnosticsPanel = fixture.body.querySelector("#diagnostics-panel");
      assert.ok(diagnosticsPanel);
      assert.equal(diagnosticsPanel.querySelector(".diagnostics-center")?.textContent, "—");
      fixture.diagnosticsButton.dispatch("click");
      assert.equal(
        diagnosticsPanel.querySelector(".diagnostics-center")?.textContent,
        "-0.600 + 0.000i",
      );

      // Reset View triggers toast internally via shell-owned StatusBarDom.
      fixture.resetButton.dispatch("click");
      assert.equal(statusRoot.querySelector(".status-bar-toast")?.textContent, "View reset");
      assert.ok(sent.length >= 2);

      shell.dispose();
      shell.dispose();
      assert.equal(fixture.body.querySelector(".status-bar-root"), undefined);
      assert.equal(fixture.body.querySelector("#diagnostics-panel"), undefined);
    } finally {
      fixture.restore();
    }
  });
});
