import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { createCoordinateInput } from "./coordinate_input_dom.ts";

type Listener = (event: unknown) => void;

class FakeNode {
  public readonly tagName: string;
  public readonly children: FakeNode[] = [];
  public readonly attributes = new Map<string, string>();

  public readonly classList = {
    tokens: new Set<string>(),
    add: (...items: string[]): void => {
      for (const item of items) this.classList.tokens.add(item);
    },
  };

  readonly #listeners = new Map<string, Set<Listener>>();
  public id = "";
  public type = "";
  public inputMode = "";
  public spellcheck = false;
  public autocomplete = "";
  public value = "";
  public textContent = "";
  public htmlFor = "";

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public append(...nodes: FakeNode[]): void {
    this.children.push(...nodes);
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public removeAttribute(name: string): void {
    this.attributes.delete(name);
  }

  public addEventListener(
    type: string,
    listener: Listener,
    options?: AddEventListenerOptions,
  ): void {
    const bucket = this.#listeners.get(type) ?? new Set<Listener>();
    bucket.add(listener);
    this.#listeners.set(type, bucket);
    options?.signal?.addEventListener("abort", () => {
      bucket.delete(listener);
    });
  }

  public dispatch(type: string, event: unknown = {}): void {
    for (const listener of this.#listeners.get(type) ?? []) {
      listener(event);
    }
  }

  public findFirst(tag: string): FakeNode | undefined {
    const target = tag.toUpperCase();
    for (const child of this.children) {
      if (child.tagName === target) return child;
      const nested = child.findFirst(tag);
      if (nested) return nested;
    }
    return undefined;
  }
}

function withFakeDocument(
  run: (setActiveElement: (node: FakeNode | undefined) => void) => void,
): void {
  let activeElement: FakeNode | undefined = undefined;
  const previousDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  Object.defineProperty(globalThis, "document", {
    configurable: true,
    writable: true,
    value: {
      get activeElement(): FakeNode | undefined {
        return activeElement;
      },
      createElement: (tag: string): FakeNode => new FakeNode(tag),
    },
  });
  try {
    run(node => {
      activeElement = node;
    });
  } finally {
    if (previousDocument) Object.defineProperty(globalThis, "document", previousDocument);
    else Reflect.deleteProperty(globalThis, "document");
  }
}

void describe("createCoordinateInput", () => {
  void it("parses high-precision decimal and scientific strings without clamping, flags invalid text, and reverts on blur", () => {
    withFakeDocument(setActiveElement => {
      const emitted: number[] = [];
      const abort = new AbortController();
      const control = createCoordinateInput({
        labelText: "cx",
        initialValue: -0.8,
        onChange: value => {
          emitted.push(value);
        },
        signal: abort.signal,
      });

      const root = control.element as unknown as FakeNode;
      const label = root.findFirst("label");
      const input = root.findFirst("input");
      assert.ok(label && input);
      assert.equal(input.type, "text");
      assert.equal(input.inputMode, "decimal");
      assert.equal(label.htmlFor, input.id);
      assert.equal(input.value, "-0.8");

      // High-precision negative coordinate outside [-2, 2] emits verbatim without slider clamping.
      input.value = "-2.543210987654321";
      input.dispatch("input");
      assert.deepEqual(emitted, [-2.543210987654321]);
      assert.equal(input.attributes.has("aria-invalid"), false);

      // Scientific notation parses cleanly and preserves focused equivalent representation on sync.
      setActiveElement(input);
      input.value = "1.25e-4";
      input.dispatch("input");
      assert.deepEqual(emitted, [-2.543210987654321, 0.000125]);
      control.sync(0.000125);
      assert.equal(input.value, "1.25e-4");

      // Non-finite overflow (1e500) and incomplete strings mark aria-invalid without emitting.
      input.value = "1e500";
      input.dispatch("input");
      assert.equal(input.attributes.get("aria-invalid"), "true");
      assert.equal(emitted.length, 2);

      // Empty intermediate text clears aria-invalid and reverts to last valid value on blur.
      input.value = "";
      input.dispatch("input");
      assert.equal(input.attributes.has("aria-invalid"), false);
      input.dispatch("blur");
      assert.equal(input.value, "0.000125");
      assert.equal(input.attributes.has("aria-invalid"), false);

      // Negative zero normalizes to positive 0.
      input.value = "-0";
      input.dispatch("change");
      assert.equal(Object.is(emitted.at(-1), 0), true);
      assert.equal(input.value, "0");

      // Programmatic sync updates DOM without re-emitting and AbortSignal detaches listeners.
      setActiveElement(undefined);
      control.sync(-0.390540870218399);
      assert.equal(input.value, "-0.390540870218399");
      assert.equal(emitted.length, 3);

      abort.abort();
      input.value = "0.5";
      input.dispatch("input");
      assert.equal(emitted.length, 3);
    });
  });
});
