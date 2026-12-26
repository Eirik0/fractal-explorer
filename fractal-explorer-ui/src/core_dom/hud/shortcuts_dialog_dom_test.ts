import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { SHORTCUT_SECTIONS } from "../input/shortcut_registry.ts";
import { createShortcutsDialog } from "./shortcuts_dialog_dom.ts";

class FakeDomElement {
  public readonly tagName: string;
  public readonly children: FakeDomElement[] = [];
  public readonly attributes = new Map<string, string>();

  public readonly classList = {
    tokens: new Set<string>(),
    add: (...items: string[]): void => {
      for (const item of items) this.classList.tokens.add(item);
    },
    has: (item: string): boolean => this.classList.tokens.has(item),
  };

  readonly #listeners = new Map<string, (() => void)[]>();
  public id = "";
  public type = "";
  public textContent = "";
  public ariaLabel = "";
  public tabIndex = -1;
  public closeCount = 0;

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public append(...nodes: FakeDomElement[]): void {
    this.children.push(...nodes);
  }

  public close(): void {
    this.closeCount += 1;
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public addEventListener(
    eventType: string,
    listener: () => void,
    options?: AddEventListenerOptions,
  ): void {
    const bucket = this.#listeners.get(eventType) ?? [];
    bucket.push(listener);
    this.#listeners.set(eventType, bucket);
    options?.signal?.addEventListener("abort", () => {
      this.#listeners.delete(eventType);
    });
  }

  public click(): void {
    for (const listener of this.#listeners.get("click") ?? []) {
      listener();
    }
  }

  public findAllByTag(tagName: string): FakeDomElement[] {
    const target = tagName.toUpperCase();
    const matches: FakeDomElement[] = [];
    for (const child of this.children) {
      if (child.tagName === target) {
        matches.push(child);
      }
      matches.push(...child.findAllByTag(target));
    }
    return matches;
  }
}

void describe("createShortcutsDialog", () => {
  void it("builds an accessible modal dialog populated from shortcut sections and closes on button click", () => {
    const previousDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
    Object.defineProperty(globalThis, "document", {
      configurable: true,
      writable: true,
      value: {
        createElement: (tag: string): FakeDomElement => new FakeDomElement(tag),
      },
    });

    try {
      const abort = new AbortController();
      const dialog = createShortcutsDialog(SHORTCUT_SECTIONS, abort.signal);
      const fakeDialog = dialog as unknown as FakeDomElement;
      const fakeCloseButton = fakeDialog
        .findAllByTag("button")
        .find(button => button.classList.has("dialog-close"));
      assert.ok(fakeCloseButton);

      assert.equal(fakeDialog.tagName, "DIALOG");
      assert.equal(fakeDialog.id, "shortcuts-dialog");
      assert.equal(fakeDialog.attributes.get("aria-labelledby"), "shortcuts-dialog-title");
      assert.equal(fakeCloseButton.type, "button");
      assert.equal(fakeCloseButton.ariaLabel, "Close shortcuts");

      const fakeBody = fakeDialog
        .findAllByTag("div")
        .find(node => node.classList.has("dialog-body"));
      assert.ok(fakeBody);
      assert.equal(fakeBody.tabIndex, 0);
      assert.equal(fakeBody.attributes.get("role"), "region");
      assert.equal(fakeBody.attributes.get("aria-labelledby"), "shortcuts-dialog-title");

      const sectionHeadings = fakeDialog.findAllByTag("h3").map(node => node.textContent);
      assert.deepEqual(sectionHeadings, ["Keyboard", "Mouse & Touchpad", "Touch"]);

      let expectedEntries = 0;
      for (const section of SHORTCUT_SECTIONS) {
        expectedEntries += section.entries.length;
      }
      assert.equal(fakeDialog.findAllByTag("dt").length, expectedEntries);
      assert.equal(fakeDialog.findAllByTag("dd").length, expectedEntries);

      fakeCloseButton.click();
      assert.equal(fakeDialog.closeCount, 1);

      abort.abort();
      fakeCloseButton.click();
      assert.equal(fakeDialog.closeCount, 1);
    } finally {
      if (previousDocument) {
        Object.defineProperty(globalThis, "document", previousDocument);
      } else {
        Reflect.deleteProperty(globalThis, "document");
      }
    }
  });
});
