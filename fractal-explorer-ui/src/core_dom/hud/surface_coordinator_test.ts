import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { HudSurfaceCoordinator } from "./surface_coordinator.ts";

type GenericListener = (event: unknown) => void;

class FakeElement {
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

  public readonly listeners = new Map<string, Set<GenericListener>>();
  public readonly descendants = new Set<FakeElement>();
  public scrollTop = 0;
  public focusCount = 0;
  public blurCount = 0;
  public onFocus: (() => void) | undefined = undefined;
  public onBlur: (() => void) | undefined = undefined;

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public contains(node: unknown): boolean {
    return node === this || (node instanceof FakeElement && this.descendants.has(node));
  }

  public focus(): void {
    if (this.classList.has("hidden")) {
      return;
    }
    this.focusCount += 1;
    this.onFocus?.();
  }

  public blur(): void {
    this.blurCount += 1;
    this.onBlur?.();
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
}

class FakeDialogElement extends FakeElement {
  public open = false;

  public showModal(): void {
    this.open = true;
  }

  public close(): void {
    if (!this.open) {
      return;
    }
    this.open = false;
    this.dispatch("close");
  }
}

interface CoordinatorHarness {
  readonly body: FakeElement;
  readonly coordinator: HudSurfaceCoordinator;
  readonly dispatchGlobalKeyDown: (key: string, defaultPrevented?: boolean) => boolean;
  readonly setActiveElement: (element: FakeElement | undefined) => void;
  readonly restore: () => void;
}

function createCoordinatorHarness(): CoordinatorHarness {
  const globalListeners = new Map<string, Set<GenericListener>>();
  const savedGlobals = new Map<string, PropertyDescriptor | undefined>();
  const body = new FakeElement();
  const documentElement = new FakeElement();
  let activeElement: FakeElement | undefined = body;

  const override = (name: string, value: unknown): void => {
    savedGlobals.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, {
      configurable: true,
      writable: true,
      value,
    });
  };

  override("HTMLElement", FakeElement);
  override(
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
  override("document", {
    body,
    documentElement,
    get activeElement(): FakeElement | undefined {
      return activeElement;
    },
  });

  const coordinator = new HudSurfaceCoordinator();
  return {
    body,
    coordinator,
    dispatchGlobalKeyDown: (key: string, defaultPrevented = false): boolean => {
      let prevented = defaultPrevented;
      const event = {
        key,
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
      return prevented;
    },
    setActiveElement: (element: FakeElement | undefined): void => {
      activeElement = element;
    },
    restore: (): void => {
      coordinator.dispose();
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

void describe("HudSurfaceCoordinator", () => {
  void it("enforces mutual exclusion across non-modal panels, moves focus before hiding, and restores trigger focus on Escape", () => {
    const harness = createCoordinatorHarness();
    try {
      const settingsButton = new FakeElement();
      const settingsPanel = new FakeElement();
      const settingsInput = new FakeElement();
      settingsPanel.descendants.add(settingsInput);
      const presetsButton = new FakeElement();
      const presetsPanel = new FakeElement();
      const events: string[] = [];

      settingsInput.onBlur = (): void => {
        events.push(`blur:hidden=${String(settingsPanel.classList.has("hidden"))}`);
      };
      presetsButton.onFocus = (): void => {
        events.push(`focus:hidden=${String(presetsPanel.classList.has("hidden"))}`);
      };

      harness.coordinator.registerPanel({
        id: "settings",
        button: settingsButton as unknown as HTMLButtonElement,
        panel: settingsPanel as unknown as HTMLElement,
      });
      harness.coordinator.registerPanel({
        id: "presets",
        button: presetsButton as unknown as HTMLButtonElement,
        panel: presetsPanel as unknown as HTMLElement,
      });

      settingsButton.dispatch("click");
      assert.equal(settingsPanel.classList.has("hidden"), false);
      assert.equal(settingsButton.attributes.get("aria-expanded"), "true");
      assert.equal(harness.body.classList.has("hud-panel-open"), true);

      // Opening another panel blurs focused descendants before hiding the outgoing panel and
      // moves focus to the newly opened panel trigger instead of dropping to document.body.
      harness.setActiveElement(settingsInput);
      harness.coordinator.openPanel("presets");
      assert.equal(settingsPanel.classList.has("hidden"), true);
      assert.equal(settingsButton.attributes.get("aria-expanded"), "false");
      assert.equal(settingsButton.focusCount, 0);
      assert.equal(settingsInput.blurCount, 1);
      assert.equal(presetsPanel.classList.has("hidden"), false);
      assert.equal(presetsButton.attributes.get("aria-expanded"), "true");
      assert.equal(presetsButton.focusCount, 1);

      // Already-handled Escape (e.g. marquee cancellation) leaves the open panel intact.
      assert.equal(harness.dispatchGlobalKeyDown("Escape", true), true);
      assert.equal(presetsPanel.classList.has("hidden"), false);

      // Unhandled Escape focuses visible presetsButton before hiding presetsPanel.
      assert.equal(harness.dispatchGlobalKeyDown("Escape", false), true);
      assert.equal(presetsPanel.classList.has("hidden"), true);
      assert.equal(presetsButton.attributes.get("aria-expanded"), "false");
      assert.equal(presetsButton.focusCount, 2);
      assert.equal(harness.body.classList.has("hud-panel-open"), false);
      assert.deepEqual(events, ["blur:hidden=false", "focus:hidden=false", "focus:hidden=false"]);

      // Toggling a panel closed via shortcut restores trigger focus only when focus was inside it.
      const presetsCard = new FakeElement();
      presetsPanel.descendants.add(presetsCard);
      const stage = new FakeElement();
      harness.coordinator.openPanel("presets");
      harness.setActiveElement(presetsCard);
      harness.coordinator.togglePanel("presets");
      assert.equal(presetsPanel.classList.has("hidden"), true);
      assert.equal(presetsButton.focusCount, 3);

      harness.coordinator.openPanel("presets");
      harness.setActiveElement(stage);
      harness.coordinator.togglePanel("presets");
      assert.equal(presetsPanel.classList.has("hidden"), true);
      assert.equal(presetsButton.focusCount, 3);
    } finally {
      harness.restore();
    }
  });

  void it("tracks modal dialogs, respects backdrop clicks, preserves underlying panels on Escape, and restores opener focus", () => {
    const harness = createCoordinatorHarness();
    try {
      const settingsButton = new FakeElement();
      const settingsPanel = new FakeElement();
      const helpButton = new FakeElement();
      const dialog = new FakeDialogElement();
      const stage = new FakeElement();

      harness.coordinator.registerPanel({
        id: "settings",
        button: settingsButton as unknown as HTMLButtonElement,
        panel: settingsPanel as unknown as HTMLElement,
      });
      harness.coordinator.registerDialog({
        id: "shortcuts",
        dialog: dialog as unknown as HTMLDialogElement,
        trigger: helpButton as unknown as HTMLButtonElement,
      });

      settingsButton.dispatch("click");
      harness.setActiveElement(stage);

      // Toggling dialog via keyboard records activeElement (#viewport-stage) for focus return.
      harness.coordinator.toggleDialog("shortcuts");
      assert.equal(dialog.open, true);
      assert.equal(harness.coordinator.hasOpenModal(), true);
      assert.equal(helpButton.attributes.get("aria-expanded"), "true");

      // While modal is open, global Escape does not close the non-modal panel underneath.
      assert.equal(harness.dispatchGlobalKeyDown("Escape", false), false);
      assert.equal(settingsPanel.classList.has("hidden"), false);

      // Clicking the backdrop (event.target === dialog) closes the dialog and restores stage focus.
      dialog.dispatch("click", { target: dialog });
      assert.equal(dialog.open, false);
      assert.equal(harness.coordinator.hasOpenModal(), false);
      assert.equal(helpButton.attributes.get("aria-expanded"), "false");
      assert.equal(stage.focusCount, 1);

      // Disposing clears hud-panel-open even if a panel was still open.
      assert.equal(harness.body.classList.has("hud-panel-open"), true);
      harness.coordinator.dispose();
      assert.equal(harness.body.classList.has("hud-panel-open"), false);
    } finally {
      harness.restore();
    }
  });

  void it("invokes onAfterOpen after removing .hidden and onBeforeClose before applying .hidden", () => {
    const harness = createCoordinatorHarness();
    try {
      const settingsButton = new FakeElement();
      const settingsPanel = new FakeElement();
      const presetsButton = new FakeElement();
      const presetsPanel = new FakeElement();
      const lifecycle: string[] = [];

      harness.coordinator.registerPanel({
        id: "settings",
        button: settingsButton as unknown as HTMLButtonElement,
        panel: settingsPanel as unknown as HTMLElement,
        onAfterOpen: () => {
          lifecycle.push(`settings:open:hidden=${String(settingsPanel.classList.has("hidden"))}`);
        },
        onBeforeClose: () => {
          lifecycle.push(`settings:close:hidden=${String(settingsPanel.classList.has("hidden"))}`);
        },
      });
      harness.coordinator.registerPanel({
        id: "presets",
        button: presetsButton as unknown as HTMLButtonElement,
        panel: presetsPanel as unknown as HTMLElement,
        onAfterOpen: () => {
          lifecycle.push(`presets:open:hidden=${String(presetsPanel.classList.has("hidden"))}`);
        },
        onBeforeClose: () => {
          lifecycle.push(`presets:close:hidden=${String(presetsPanel.classList.has("hidden"))}`);
        },
      });

      harness.coordinator.openPanel("settings");
      // Opening the already-active panel is a no-op and does not re-fire lifecycle hooks.
      harness.coordinator.openPanel("settings");
      harness.coordinator.openPanel("presets");
      harness.coordinator.closeActivePanel(false);

      assert.deepEqual(lifecycle, [
        "settings:open:hidden=false",
        "settings:close:hidden=false",
        "presets:open:hidden=false",
        "presets:close:hidden=false",
      ]);
    } finally {
      harness.restore();
    }
  });
});
