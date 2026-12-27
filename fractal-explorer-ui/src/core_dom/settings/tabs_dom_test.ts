import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { initializeSettingsTabs } from "./tabs_dom.ts";

type FakeListener = (event?: unknown) => void;

class FakeTabNode {
  public readonly children: FakeTabNode[] = [];
  public readonly attributes = new Map<string, string>();

  public readonly classList = {
    tokens: new Set<string>(),
    add: (...items: string[]): void => {
      for (const item of items) this.classList.tokens.add(item);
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

  readonly #listeners = new Map<string, Set<FakeListener>>();
  public id = "";
  public tabIndex = 0;
  public scrollTop = 0;
  public focusCount = 0;

  public append(...nodes: FakeTabNode[]): void {
    this.children.push(...nodes);
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public getAttribute(name: string): string | undefined {
    return this.attributes.get(name);
  }

  public focus(): void {
    this.focusCount += 1;
  }

  public addEventListener(
    type: string,
    listener: FakeListener,
    options?: AddEventListenerOptions,
  ): void {
    const bucket = this.#listeners.get(type) ?? new Set<FakeListener>();
    bucket.add(listener);
    this.#listeners.set(type, bucket);
    options?.signal?.addEventListener("abort", () => {
      bucket.delete(listener);
    });
  }

  public dispatch(type: string, event?: unknown): void {
    for (const listener of this.#listeners.get(type) ?? []) {
      listener(event);
    }
  }

  public querySelector(selector: string): FakeTabNode | undefined {
    return this.querySelectorAll(selector)[0];
  }

  public querySelectorAll(selector: string): FakeTabNode[] {
    const matches: FakeTabNode[] = [];
    for (const child of this.children) {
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

function buildTabsFixture(): {
  readonly container: FakeTabNode;
  readonly buttons: readonly FakeTabNode[];
  readonly panels: readonly FakeTabNode[];
} {
  const container = new FakeTabNode();
  const header = new FakeTabNode();
  container.append(header);

  const buttons: FakeTabNode[] = [];
  const panels: FakeTabNode[] = [];
  const ids = ["general-tab", "fractal-tab", "render-tab", "overlay-tab", "colors-tab"];
  for (const [index, panelId] of ids.entries()) {
    const button = new FakeTabNode();
    button.id = `${panelId}-button`;
    button.classList.add("tab-button");
    button.setAttribute("aria-controls", panelId);
    if (index === 1) {
      button.classList.add("active");
    }
    header.append(button);
    buttons.push(button);

    const panel = new FakeTabNode();
    panel.id = panelId;
    panel.classList.add("tab-content");
    if (index !== 1) {
      panel.classList.add("hidden");
    }
    container.append(panel);
    panels.push(panel);
  }
  return { container, buttons, panels };
}

void describe("initializeSettingsTabs", () => {
  void it("manages WAI-ARIA roving tabindex, keyboard navigation, per-tab scroll, and lifecycle scroll hooks", () => {
    const { container, buttons, panels } = buildTabsFixture();
    const [generalTab, fractalTab, renderTab, overlayTab, colorsTab] = buttons;
    const [generalPanel, , renderPanel, overlayPanel] = panels;
    assert.ok(
      generalTab
        && fractalTab
        && renderTab
        && overlayTab
        && colorsTab
        && generalPanel
        && renderPanel
        && overlayPanel,
    );

    const abort = new AbortController();
    const tabs = initializeSettingsTabs(container as unknown as HTMLElement, abort.signal);

    // Initial state activates #fractal-tab (index 1) with roving tabindex 0 and aria-selected true.
    assert.deepEqual(
      buttons.map(button => button.attributes.get("aria-selected")),
      ["false", "true", "false", "false", "false"],
    );
    assert.deepEqual(
      buttons.map(button => button.tabIndex),
      [-1, 0, -1, -1, -1],
    );
    assert.deepEqual(
      panels.map(panel => panel.classList.has("hidden")),
      [true, false, true, true, true],
    );

    let prevented = 0;

    const sendKey = (button: FakeTabNode, key: string, altKey = false): void => {
      button.dispatch("keydown", {
        key,
        ctrlKey: false,
        altKey,
        metaKey: false,
        preventDefault: (): void => {
          prevented += 1;
        },
      });
    };

    // ArrowRight moves from Fractal (1) -> Render (2) and focuses the newly active tab.
    sendKey(fractalTab, "ArrowRight");
    assert.equal(prevented, 1);
    assert.equal(renderTab.attributes.get("aria-selected"), "true");
    assert.equal(renderTab.tabIndex, 0);
    assert.equal(renderTab.focusCount, 1);
    assert.equal(renderPanel.classList.has("hidden"), false);
    assert.equal(fractalTab.attributes.get("aria-selected"), "false");
    assert.equal(fractalTab.tabIndex, -1);

    // End jumps to Colors (4); ArrowRight wraps to General (0); ArrowLeft wraps back to Colors (4).
    sendKey(renderTab, "End");
    assert.equal(colorsTab.attributes.get("aria-selected"), "true");
    sendKey(colorsTab, "ArrowRight");
    assert.equal(generalTab.attributes.get("aria-selected"), "true");
    sendKey(generalTab, "ArrowLeft");
    assert.equal(colorsTab.attributes.get("aria-selected"), "true");
    sendKey(colorsTab, "Home");
    assert.equal(generalTab.attributes.get("aria-selected"), "true");
    assert.equal(prevented, 5);

    // Modified arrow chords (e.g. Alt+ArrowRight browser navigation) pass through untouched.
    sendKey(generalTab, "ArrowRight", true);
    assert.equal(generalTab.attributes.get("aria-selected"), "true");
    assert.equal(prevented, 5);

    // Clicking a tab activates it without stealing focus and preserves per-tab scroll positions.
    generalPanel.scrollTop = 125;
    overlayTab.dispatch("click");
    assert.equal(overlayTab.attributes.get("aria-selected"), "true");
    assert.equal(overlayTab.focusCount, 0);
    overlayPanel.scrollTop = 64;
    // Re-clicking the already-active tab must not clobber live scrollTop.
    overlayTab.dispatch("click");
    assert.equal(overlayPanel.scrollTop, 64);

    // Panel close/open hooks persist and restore the active tab's single-owner scrollTop cleanly.
    tabs.saveActiveScroll();
    overlayPanel.scrollTop = 0;
    tabs.restoreActiveScroll();
    assert.equal(overlayPanel.scrollTop, 64);

    // Switching back to General restores General's independent scroll position after display: none reset.
    generalPanel.scrollTop = 0;
    generalTab.dispatch("click");
    assert.equal(generalPanel.scrollTop, 125);

    // Resetting scroll to 0 before saving persists 0 cleanly on reopen.
    generalPanel.scrollTop = 0;
    tabs.saveActiveScroll();
    generalPanel.scrollTop = 99;
    tabs.restoreActiveScroll();
    assert.equal(generalPanel.scrollTop, 0);

    // Aborting detaches click and keydown handlers.
    abort.abort();
    renderTab.dispatch("click");
    assert.equal(generalTab.attributes.get("aria-selected"), "true");
  });
});
