import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { STATUS_TOAST_DURATION_MS, createStatusAlertsDom } from "./status_alerts_dom.ts";

class FakeAlertNode {
  public readonly tagName: string;
  public readonly children: FakeAlertNode[] = [];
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

  readonly #listeners = new Map<string, (() => void)[]>();
  public type = "";
  public textContent = "";
  public ariaLabel = "";

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public append(...nodes: FakeAlertNode[]): void {
    this.children.push(...nodes);
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public addEventListener(
    eventType: string,
    listener: () => void,
    options?: AddEventListenerOptions,
  ): void {
    const list = this.#listeners.get(eventType) ?? [];
    list.push(listener);
    this.#listeners.set(eventType, list);
    options?.signal?.addEventListener("abort", () => {
      const index = list.indexOf(listener);
      if (index >= 0) list.splice(index, 1);
    });
  }

  public dispatch(eventType: string): void {
    for (const listener of this.#listeners.get(eventType) ?? []) {
      listener();
    }
  }

  public querySelector(className: string): FakeAlertNode | undefined {
    for (const child of this.children) {
      if (child.classList.has(className)) return child;
      const nested = child.querySelector(className);
      if (nested) return nested;
    }
    return undefined;
  }
}

function withFakeDocument(run: () => void): void {
  const previousDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  Object.defineProperty(globalThis, "document", {
    configurable: true,
    writable: true,
    value: { createElement: (tag: string): FakeAlertNode => new FakeAlertNode(tag) },
  });
  try {
    run();
  } finally {
    if (previousDocument) Object.defineProperty(globalThis, "document", previousDocument);
    else Reflect.deleteProperty(globalThis, "document");
  }
}

void describe("status_alerts_dom", () => {
  void it("arbitrates live-region ownership across notices, toasts, and progress without clobbering active owners", () => {
    withFakeDocument(() => {
      let visibilityChanges = 0;
      let actionClicks = 0;
      const timers: {
        readonly id: number;
        readonly delayMs: number;
        readonly callback: () => void;
        canceled: boolean;
      }[] = [];

      const alerts = createStatusAlertsDom({
        onActionClick: () => {
          actionClicks += 1;
        },
        onVisibilityChange: () => {
          visibilityChanges += 1;
        },
        scheduleTimeout: (callback, delayMs) => {
          const id = timers.length + 1;
          timers.push({ id, delayMs, callback, canceled: false });
          return id;
        },
        cancelTimeout: id => {
          const entry = timers.find(item => item.id === id);
          if (entry) entry.canceled = true;
        },
      });

      const container = alerts.element as unknown as FakeAlertNode;
      const liveRegion = alerts.liveRegion as unknown as FakeAlertNode;
      const actionButton = container.querySelector("status-bar-action");
      const dismissButton = container.querySelector("status-bar-dismiss");
      assert.ok(actionButton && dismissButton);
      assert.equal(alerts.hasVisibleAlert(), false);

      // Progress announcement sets owner="progress"; a subsequent toast transfers ownership so
      // clearProgressAnnouncement() does not wipe out the active toast announcement.
      alerts.announceProgress("Ready at 4x");
      assert.equal(liveRegion.textContent, "Ready at 4x");
      alerts.showToast("View reset");
      assert.equal(liveRegion.textContent, "View reset");
      assert.equal(alerts.hasVisibleAlert(), true);
      alerts.clearProgressAnnouncement();
      assert.equal(liveRegion.textContent, "View reset");

      // Toast expiry clears liveRegion when owner is still "toast" and hides container.
      const firstTimer = timers[0];
      assert.ok(firstTimer);
      assert.equal(firstTimer.delayMs, STATUS_TOAST_DURATION_MS);
      firstTimer.callback();
      assert.equal(liveRegion.textContent, "");
      assert.equal(alerts.hasVisibleAlert(), false);

      // Active notice suppresses progress announcements and clears only when dismissed/hidden.
      alerts.actionNotice.show("Server disconnected", "Reconnect");
      assert.equal(liveRegion.textContent, "Server disconnected");
      alerts.announceProgress("Ready at 16x");
      assert.equal(liveRegion.textContent, "Server disconnected");
      actionButton.dispatch("click");
      assert.equal(actionClicks, 1);
      alerts.actionNotice.hide();
      assert.equal(liveRegion.textContent, "");
      assert.equal(alerts.hasVisibleAlert(), false);

      // Dismissible notice clears on dismiss click; dispose detaches listeners and cancels timers.
      alerts.showDismissibleNotice("Single-threaded fallback");
      alerts.showToast("Preset: Seahorse Valley");
      assert.equal(liveRegion.textContent, "Preset: Seahorse Valley");
      dismissButton.dispatch("click");
      // Dismissing notice while toast owns liveRegion leaves toast announcement intact.
      assert.equal(liveRegion.textContent, "Preset: Seahorse Valley");
      const secondTimer = timers[1];
      assert.ok(secondTimer && !secondTimer.canceled);
      alerts.dispose();
      assert.equal(secondTimer.canceled, true);
      assert.ok(visibilityChanges > 0);
    });
  });
});
