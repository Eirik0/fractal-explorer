import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { createActionStatusPill, createStatusPill } from "./status_pill_dom.ts";

type Listener = () => void;

class FakePillElement {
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

  public readonly children: (FakePillElement | string)[] = [];
  public readonly attributes = new Map<string, string>();
  readonly #listeners = new Map<string, Set<Listener>>();
  public type = "";
  public textContent = "";
  public ariaLabel = "";
  public removed = false;

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public append(...nodes: (FakePillElement | string)[]): void {
    this.children.push(...nodes);
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public remove(): void {
    this.removed = true;
  }

  public addEventListener(
    type: string,
    listener: Listener,
    options?: AddEventListenerOptions,
  ): void {
    let set = this.#listeners.get(type);
    if (!set) {
      set = new Set();
      this.#listeners.set(type, set);
    }
    set.add(listener);
    options?.signal?.addEventListener("abort", () => {
      set.delete(listener);
    });
  }

  public dispatch(type: string): void {
    for (const listener of this.#listeners.get(type) ?? []) {
      listener();
    }
  }

  public findAllByTag(tag: string): FakePillElement[] {
    const target = tag.toUpperCase();
    const out: FakePillElement[] = [];
    for (const child of this.children) {
      if (typeof child === "string") continue;
      if (child.tagName === target) out.push(child);
      out.push(...child.findAllByTag(target));
    }
    return out;
  }
}

function withFakeDocument<T>(run: () => T): T {
  const previousDescriptor = Object.getOwnPropertyDescriptor(globalThis, "document");
  Object.defineProperty(globalThis, "document", {
    configurable: true,
    writable: true,
    value: {
      createElement: (tag: string): FakePillElement => new FakePillElement(tag),
    },
  });
  try {
    return run();
  } finally {
    if (previousDescriptor) {
      Object.defineProperty(globalThis, "document", previousDescriptor);
    } else {
      Reflect.deleteProperty(globalThis, "document");
    }
  }
}

void describe("status_pill_dom", () => {
  void it("creates dismissible status pills with role=status isolated from the dismiss button", () => {
    withFakeDocument(() => {
      const abort = new AbortController();
      const pill = createStatusPill(
        "Single-threaded mode",
        abort.signal,
      ) as unknown as FakePillElement;
      assert.equal(pill.attributes.get("role"), undefined);
      assert.equal(pill.classList.has("status-pill"), true);
      assert.equal(pill.removed, false);

      const [iconSpan, textSpan] = pill.findAllByTag("span");
      assert.ok(iconSpan && textSpan);
      assert.equal(iconSpan.classList.has("status-pill-icon"), true);
      assert.equal(iconSpan.attributes.get("aria-hidden"), "true");
      assert.equal(textSpan.attributes.get("role"), "status");
      assert.equal(textSpan.textContent, "Single-threaded mode");

      const [dismissButton] = pill.findAllByTag("button");
      assert.ok(dismissButton);
      assert.equal(dismissButton.type, "button");
      dismissButton.dispatch("click");
      assert.equal(pill.removed, true);
    });
  });

  void it("keeps an always-mounted live region separate from the hidden visual pill and clears it on hide", () => {
    withFakeDocument(() => {
      const abort = new AbortController();
      let clicks = 0;
      const actionPill = createActionStatusPill(() => {
        clicks += 1;
      }, abort.signal);

      const container = actionPill.element as unknown as FakePillElement;
      assert.equal(container.classList.has("hidden"), false);
      const [liveRegion, visualPill] = container.children;
      assert.ok(liveRegion instanceof FakePillElement && visualPill instanceof FakePillElement);
      assert.equal(liveRegion.classList.has("sr-only"), true);
      assert.equal(liveRegion.attributes.get("role"), "status");
      assert.equal(liveRegion.textContent, "");

      assert.equal(visualPill.classList.has("status-pill"), true);
      assert.equal(visualPill.classList.has("hidden"), true);
      assert.equal(visualPill.attributes.get("role"), undefined);

      actionPill.show("Paused — active in another tab", "Reconnect");
      assert.equal(visualPill.classList.has("hidden"), false);
      assert.equal(liveRegion.textContent, "Paused — active in another tab");
      const [, visualLabel] = visualPill.findAllByTag("span");
      const [actionButton] = visualPill.findAllByTag("button");
      assert.ok(visualLabel && actionButton);
      assert.equal(visualLabel.textContent, "Paused — active in another tab");
      assert.equal(actionButton.textContent, "Reconnect");

      actionButton.dispatch("click");
      assert.equal(clicks, 1);

      actionPill.hide();
      assert.equal(visualPill.classList.has("hidden"), true);
      assert.equal(liveRegion.textContent, "");

      abort.abort();
      actionButton.dispatch("click");
      assert.equal(clicks, 1);
    });
  });
});
