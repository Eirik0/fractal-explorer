import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { formatRenderProgress } from "./render_status_format.ts";
import { STATUS_TOAST_DURATION_MS } from "./status_alerts_dom.ts";
import { STATUS_SETTLE_HOLD_MS, createStatusBarDom } from "./status_bar_dom.ts";

class FakeNode {
  public readonly tagName: string;
  public readonly children: (FakeNode | string)[] = [];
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
  };

  public readonly style = {
    setProperty: (name: string, value: string): void => {
      this.setPropertyCalls += 1;
      this.styles.set(name, value);
    },
  };

  readonly #listeners = new Map<string, (() => void)[]>();
  public id = "";
  public type = "";
  public textContent = "";
  public ariaLabel = "";
  public removed = false;
  public setPropertyCalls = 0;
  public setAttributeCalls = 0;

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public append(...nodes: (FakeNode | string)[]): void {
    this.children.push(...nodes);
  }

  public replaceChildren(...nodes: (FakeNode | string)[]): void {
    this.children.length = 0;
    this.children.push(...nodes);
  }

  public remove(): void {
    this.removed = true;
  }

  public setAttribute(name: string, value: string): void {
    this.setAttributeCalls += 1;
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
    const listeners = this.#listeners.get(eventType);
    if (!listeners) return;
    for (const listener of listeners) {
      listener();
    }
  }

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

interface ScheduledTimer {
  readonly id: number;
  readonly delayMs: number;
  readonly callback: () => void;
  canceled: boolean;
}

function requireNode(root: FakeNode, selector: string): FakeNode {
  const node = root.querySelector(selector);
  assert.ok(node, `Expected node matching ${selector}`);
  return node;
}

function withFakeDom(run: () => void): void {
  const previousDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  Object.defineProperty(globalThis, "document", {
    configurable: true,
    writable: true,
    value: {
      createElement: (tag: string): FakeNode => new FakeNode(tag),
    },
  });
  try {
    run();
  } finally {
    if (previousDocument) Object.defineProperty(globalThis, "document", previousDocument);
    else Reflect.deleteProperty(globalThis, "document");
  }
}

void describe("status_bar_dom", () => {
  void it("mounts pre-init notices, keeps persistent notices isolated from toasts, and announces milestones only", () => {
    withFakeDom(() => {
      let actionClicks = 0;
      const timers: ScheduledTimer[] = [];
      const bar = createStatusBarDom({
        onActionClick: () => {
          actionClicks += 1;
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

      const root = bar.element as unknown as FakeNode;
      const liveRegion = requireNode(root, ".sr-only");
      const statusBar = requireNode(root, "#status-bar");
      const alerts = requireNode(root, ".status-bar-alerts");
      const notice = requireNode(root, ".status-bar-notice");
      const actionButton = requireNode(root, ".status-bar-action");
      const dismissButton = requireNode(root, ".status-bar-dismiss");
      const meter = requireNode(root, ".status-bar-meter");
      const percent = requireNode(root, ".status-bar-percent");
      const toast = requireNode(root, ".status-bar-toast");

      assert.equal(liveRegion.attributes.get("role"), "status");
      assert.equal(liveRegion.attributes.get("aria-live"), "polite");
      assert.equal(statusBar.classList.has("hidden"), true);
      assert.equal(alerts.classList.has("hidden"), true);
      assert.equal(meter.classList.has("hidden"), true);
      assert.deepEqual(
        statusBar.children.map(child =>
          typeof child === "string" ? child : [...child.classList.tokens].join("."),
        ),
        ["ui-panel.status-bar-alerts.hidden", "ui-panel.status-bar-meter.hidden"],
      );
      assert.deepEqual(
        alerts.children.map(child =>
          typeof child === "string" ? child : [...child.classList.tokens].join("."),
        ),
        ["status-bar-notice.hidden", "status-bar-toast.hidden"],
      );

      // Pre-ServerInit standalone toast reveals the alerts panel without revealing the meter.
      bar.showToast("Pre-init toast");
      assert.equal(statusBar.classList.has("hidden"), false);
      assert.equal(alerts.classList.has("hidden"), false);
      assert.equal(toast.classList.has("hidden"), false);
      assert.equal(toast.textContent, "Pre-init toast");
      assert.equal(meter.classList.has("hidden"), true);
      const preInitTimer = timers[0];
      assert.ok(preInitTimer);
      assert.equal(preInitTimer.delayMs, STATUS_TOAST_DURATION_MS);
      preInitTimer.callback();
      assert.equal(toast.classList.has("hidden"), true);
      assert.equal(alerts.classList.has("hidden"), true);
      assert.equal(statusBar.classList.has("hidden"), true);

      // Pre-ServerInit action notice reveals alerts without revealing the meter.
      bar.actionNotice.show("Server disconnected", "Reconnect");
      assert.equal(statusBar.classList.has("hidden"), false);
      assert.equal(notice.classList.has("hidden"), false);
      assert.equal(actionButton.classList.has("hidden"), false);
      assert.equal(dismissButton.classList.has("hidden"), true);
      assert.equal(meter.classList.has("hidden"), true);
      assert.equal(liveRegion.textContent, "Server disconnected");
      actionButton.dispatch("click");
      assert.equal(actionClicks, 1);

      // Ephemeral toast auto-expires without clobbering the persistent action notice.
      bar.showToast("View reset");
      assert.equal(toast.classList.has("hidden"), false);
      assert.equal(toast.textContent, "View reset");
      assert.equal(notice.classList.has("hidden"), false);
      const toastTimer = timers[1];
      assert.ok(toastTimer);
      assert.equal(toastTimer.delayMs, STATUS_TOAST_DURATION_MS);
      toastTimer.callback();
      assert.equal(toast.classList.has("hidden"), true);
      assert.equal(notice.classList.has("hidden"), false);

      // Hiding action notice clears notice and liveRegion; active progress ticks never spam liveRegion.
      bar.actionNotice.hide();
      assert.equal(notice.classList.has("hidden"), true);
      assert.equal(liveRegion.textContent, "");

      const enabledPasses = (1 << 5) | (1 << 6) | (1 << 7);
      bar.setRenderStatus(
        formatRenderProgress({
          phase: "progress",
          active: true,
          passIndex: 6,
          completedPasses: 1 << 5,
          enabledPasses,
          passProgress: [0, 0, 0, 0, 0, 255, 128, 0, 0, 0, 0, 0, 0],
        }),
      );
      assert.equal(liveRegion.textContent, "");
      assert.equal(meter.classList.has("hidden"), false);
      assert.equal(meter.classList.has("auto-hidden"), false);
      assert.equal(percent.classList.has("hidden"), false);
      const tiers = root.querySelectorAll(".status-bar-tier");
      assert.deepEqual(
        tiers.map(tier => tier.styles.get("--tier-progress")),
        ["100.0%", "50.2%", "0.0%"],
      );
      assert.deepEqual(
        tiers.map(tier => tier.classList.has("empty")),
        [false, false, true],
      );
      assert.deepEqual(
        tiers.map(tier => tier.styles.get("--tier-height")),
        ["5.00%", "22.36%", "100.00%"],
      );
      assert.deepEqual(
        tiers.map(tier => tier.styles.get("--tier-hue")),
        ["4", "70", "144"],
      );

      // Advancing only pass 6 writes --tier-progress only to tier 1 and skips unchanged ARIA attrs.
      const beforeTierWrites = tiers.map(tier => tier.setPropertyCalls);
      const beforeMeterAttributes = meter.setAttributeCalls;
      bar.setRenderStatus(
        formatRenderProgress({
          phase: "progress",
          active: true,
          passIndex: 6,
          completedPasses: 1 << 5,
          enabledPasses,
          passProgress: [0, 0, 0, 0, 0, 255, 130, 0, 0, 0, 0, 0, 0],
        }),
      );
      assert.deepEqual(
        tiers.map(tier => tier.setPropertyCalls),
        [beforeTierWrites[0], (beforeTierWrites[1] ?? 0) + 1, beforeTierWrites[2]],
      );
      assert.equal(meter.setAttributeCalls, beforeMeterAttributes);

      // Dismissible COI notice clears on dismiss click while keeping the status dock visible.
      bar.showDismissibleNotice("Single-threaded fallback");
      assert.equal(dismissButton.classList.has("hidden"), false);
      assert.equal(actionButton.classList.has("hidden"), true);
      dismissButton.dispatch("click");
      assert.equal(notice.classList.has("hidden"), true);
      assert.equal(statusBar.classList.has("hidden"), false);

      bar.dispose();
      assert.equal(root.removed, true);
    });
  });

  void it("holds settled emerald briefly before auto-hiding, stays visible while paused, and cancels timers on restart or dispose", () => {
    withFakeDom(() => {
      const timers: ScheduledTimer[] = [];
      const bar = createStatusBarDom({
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

      const root = bar.element as unknown as FakeNode;
      const liveRegion = requireNode(root, ".sr-only");
      const meter = requireNode(root, ".status-bar-meter");
      const percent = requireNode(root, ".status-bar-percent");
      const enabledPasses = (1 << 5) | (1 << 6) | (1 << 7);

      // Active render shows immediately with no auto-hide timer armed.
      bar.setRenderStatus(
        formatRenderProgress({
          phase: "progress",
          active: true,
          passIndex: 6,
          completedPasses: 1 << 5,
          enabledPasses,
          passProgress: [0, 0, 0, 0, 0, 255, 128, 0, 0, 0, 0, 0, 0],
        }),
      );
      assert.equal(timers.length, 0);
      assert.equal(meter.classList.has("auto-hidden"), false);

      // Paused mid-render stays visible with zero auto-hide timer.
      bar.setRenderStatus(
        formatRenderProgress({
          phase: "progress",
          active: false,
          passIndex: 6,
          completedPasses: 1 << 5,
          enabledPasses,
          passProgress: [0, 0, 0, 0, 0, 255, 128, 0, 0, 0, 0, 0, 0],
        }),
      );
      assert.equal(timers.length, 0);
      assert.equal(meter.classList.has("auto-hidden"), false);
      assert.match(percent.textContent, /^Paused/u);

      // Resume then settle: holds settled emerald for STATUS_SETTLE_HOLD_MS, then fades out.
      bar.setRenderStatus(
        formatRenderProgress({
          phase: "progress",
          active: true,
          passIndex: 7,
          completedPasses: (1 << 5) | (1 << 6),
          enabledPasses,
          passProgress: [0, 0, 0, 0, 0, 255, 255, 128, 0, 0, 0, 0, 0],
        }),
      );
      const settledStatus = formatRenderProgress({
        phase: "progress",
        active: false,
        passIndex: 7,
        completedPasses: enabledPasses,
        enabledPasses,
        passProgress: [0, 0, 0, 0, 0, 255, 255, 255, 0, 0, 0, 0, 0],
      });
      bar.setRenderStatus(settledStatus);
      assert.equal(liveRegion.textContent, "Ready at 4x");
      assert.equal(meter.classList.has("auto-hidden"), false);
      assert.equal(percent.textContent, "");
      assert.equal(percent.classList.has("hidden"), true);
      assert.equal(timers.length, 1);
      const firstSettleTimer = timers[0];
      assert.ok(firstSettleTimer);
      assert.equal(firstSettleTimer.delayMs, STATUS_SETTLE_HOLD_MS);

      // Duplicate settled status does not arm a second timer.
      bar.setRenderStatus(settledStatus);
      assert.equal(timers.length, 1);

      // Firing the hold timer marks the meter auto-hidden.
      firstSettleTimer.callback();
      assert.equal(meter.classList.has("auto-hidden"), true);

      // Duplicate settled status after auto-hide keeps it hidden.
      bar.setRenderStatus(settledStatus);
      assert.equal(meter.classList.has("auto-hidden"), true);
      assert.equal(timers.length, 1);

      // Restarting clears auto-hidden and the prior Ready announcement immediately.
      bar.setRenderStatus(
        formatRenderProgress({ phase: "restarting", active: true, enabledPasses }),
      );
      assert.equal(liveRegion.textContent, "");
      assert.equal(meter.classList.has("auto-hidden"), false);
      assert.equal(percent.classList.has("hidden"), false);

      // Pausing during restarting keeps the meter visible at Paused (0%) without a Ready flash.
      bar.setRenderStatus(
        formatRenderProgress({ phase: "restarting", active: false, enabledPasses }),
      );
      assert.equal(liveRegion.textContent, "");
      assert.equal(meter.classList.has("auto-hidden"), false);
      assert.equal(percent.textContent, "Paused (0%)");
      assert.equal(timers.length, 1);

      // Resuming and settling again arms a new timer; restarting before expiry cancels it cleanly.
      bar.setRenderStatus(
        formatRenderProgress({ phase: "restarting", active: true, enabledPasses }),
      );
      bar.setRenderStatus(settledStatus);
      assert.equal(liveRegion.textContent, "Ready at 4x");
      assert.equal(timers.length, 2);
      const secondSettleTimer = timers[1];
      assert.ok(secondSettleTimer);
      assert.equal(secondSettleTimer.canceled, false);
      bar.setRenderStatus(
        formatRenderProgress({ phase: "restarting", active: true, enabledPasses }),
      );
      assert.equal(secondSettleTimer.canceled, true);
      assert.equal(meter.classList.has("auto-hidden"), false);

      // Dispose cancels an active settle hold timer.
      bar.setRenderStatus(settledStatus);
      assert.equal(timers.length, 3);
      const thirdSettleTimer = timers[2];
      assert.ok(thirdSettleTimer);
      bar.dispose();
      assert.equal(thirdSettleTimer.canceled, true);
      assert.equal(root.removed, true);
    });
  });
});
