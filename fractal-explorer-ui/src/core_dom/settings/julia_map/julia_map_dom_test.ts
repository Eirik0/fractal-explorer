import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { createJuliaMapDom } from "./julia_map_dom.ts";

class FakeNode {
  public readonly tagName: string;
  public readonly children: FakeNode[] = [];
  public readonly attributes = new Map<string, string>();
  public readonly styleProperties = new Map<string, string>();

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
  };

  public readonly style = {
    setProperty: (name: string, value: string): void => {
      this.styleProperties.set(name, value);
    },
  };

  public id = "";
  public alt = "";
  public draggable = true;
  public decoding = "";
  public width = 0;
  public height = 0;
  public tabIndex = -1;
  public textContent = "";

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public append(...nodes: FakeNode[]): void {
    this.children.push(...nodes);
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public findFirst(predicate: (node: FakeNode) => boolean): FakeNode | undefined {
    for (const child of this.children) {
      if (predicate(child)) return child;
      const nested = child.findFirst(predicate);
      if (nested) return nested;
    }
    return undefined;
  }
}

void describe("createJuliaMapDom", () => {
  void it("builds an accessible static-image map frame and updates reticle CSS properties cleanly", () => {
    const previousDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
    Object.defineProperty(globalThis, "document", {
      configurable: true,
      writable: true,
      value: {
        createElement: (tag: string): FakeNode => new FakeNode(tag),
      },
    });

    try {
      const dom = createJuliaMapDom({ x: 0.25, y: 0.75, inBounds: true });
      const root = dom.element as unknown as FakeNode;
      const frame = dom.mapFrame as unknown as FakeNode;
      const label = root.findFirst(node => node.tagName === "SPAN");
      const image = frame.findFirst(node => node.tagName === "IMG");
      const reticle = frame.findFirst(node => node.classList.has("julia-map-reticle"));

      assert.ok(label && image && reticle);
      assert.equal(frame.tabIndex, 0);
      assert.equal(frame.attributes.get("role"), "application");
      assert.equal(frame.attributes.get("aria-labelledby"), label.id);
      assert.match(image.attributes.get("src") ?? "", /mandelbrot_map\.png$/u);
      assert.equal(image.draggable, false);
      assert.equal(image.width, 240);
      assert.equal(image.height, 240);
      assert.equal(reticle.styleProperties.get("--reticle-x"), "25.0000%");
      assert.equal(reticle.styleProperties.get("--reticle-y"), "75.0000%");
      assert.equal(reticle.classList.has("out-of-bounds"), false);

      dom.setReticle({ x: 1, y: 0, inBounds: false });
      assert.equal(reticle.styleProperties.get("--reticle-x"), "100.0000%");
      assert.equal(reticle.styleProperties.get("--reticle-y"), "0.0000%");
      assert.equal(reticle.classList.has("out-of-bounds"), true);
    } finally {
      if (previousDocument) Object.defineProperty(globalThis, "document", previousDocument);
      else Reflect.deleteProperty(globalThis, "document");
    }
  });
});
