import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { InlineJuliaMap } from "./julia_map.ts";
import { MANDELBROT_MAP_CENTER_X, MANDELBROT_MAP_CENTER_Y } from "./julia_map_math.ts";

type Listener = (event: unknown) => void;

class FakeMapNode {
  public readonly tagName: string;
  public readonly children: FakeMapNode[] = [];
  public readonly attributes = new Map<string, string>();
  public readonly styleProperties = new Map<string, string>();
  public readonly capturedPointers = new Set<number>();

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

  readonly #listeners = new Map<string, Set<Listener>>();
  public id = "";
  public alt = "";
  public draggable = true;
  public decoding = "";
  public width = 0;
  public height = 0;
  public tabIndex = -1;
  public textContent = "";
  public focusCount = 0;
  public rectSize = { width: 240, height: 240 };

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public append(...nodes: FakeMapNode[]): void {
    this.children.push(...nodes);
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public focus(): void {
    this.focusCount += 1;
  }

  public setPointerCapture(pointerId: number): void {
    this.capturedPointers.add(pointerId);
  }

  public hasPointerCapture(pointerId: number): boolean {
    return this.capturedPointers.has(pointerId);
  }

  public releasePointerCapture(pointerId: number): void {
    this.capturedPointers.delete(pointerId);
  }

  public getBoundingClientRect(): {
    readonly left: number;
    readonly top: number;
    readonly width: number;
    readonly height: number;
  } {
    return { left: 100, top: 50, width: this.rectSize.width, height: this.rectSize.height };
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

  public dispatch(type: string, event: unknown): void {
    for (const listener of this.#listeners.get(type) ?? []) {
      listener(event);
    }
  }

  public findFirst(predicate: (node: FakeMapNode) => boolean): FakeMapNode | undefined {
    for (const child of this.children) {
      if (predicate(child)) return child;
      const nested = child.findFirst(predicate);
      if (nested) return nested;
    }
    return undefined;
  }
}

interface FakeRafScheduler {
  readonly flushNext: () => void;
  readonly pendingCount: () => number;
}

interface MapHarness {
  readonly map: InlineJuliaMap;
  readonly frame: FakeMapNode;
  readonly reticle: FakeMapNode;
  readonly selected: readonly (readonly [number, number])[];
  readonly raf: FakeRafScheduler;
  readonly abort: AbortController;
}

function withMapHarness(run: (harness: MapHarness) => void): void {
  const saved = new Map<string, PropertyDescriptor | undefined>();

  const setGlobal = (name: string, value: unknown): void => {
    saved.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
  };

  let nextRafId = 1;
  const scheduled = new Map<number, FrameRequestCallback>();
  setGlobal("document", {
    createElement: (tag: string): FakeMapNode => new FakeMapNode(tag),
  });
  setGlobal("requestAnimationFrame", (callback: FrameRequestCallback): number => {
    const id = nextRafId;
    nextRafId += 1;
    scheduled.set(id, callback);
    return id;
  });
  setGlobal("cancelAnimationFrame", (id: number): void => {
    scheduled.delete(id);
  });

  const selected: [number, number][] = [];
  const abort = new AbortController();
  const map = new InlineJuliaMap(
    -0.8,
    0.156,
    (cx, cy) => {
      selected.push([cx, cy]);
    },
    abort.signal,
  );
  const root = map.element as unknown as FakeMapNode;
  const frame = root.findFirst(node => node.classList.has("julia-map-frame"));
  const reticle = root.findFirst(node => node.classList.has("julia-map-reticle"));
  assert.ok(frame && reticle);

  const raf: FakeRafScheduler = {
    flushNext: (): void => {
      const first = scheduled.entries().next();
      if (first.done) return;
      const [id, callback] = first.value;
      scheduled.delete(id);
      callback(16);
    },
    pendingCount: (): number => scheduled.size,
  };

  try {
    run({ map, frame, reticle, selected, raf, abort });
  } finally {
    abort.abort();
    for (const [name, descriptor] of saved) {
      if (descriptor) Object.defineProperty(globalThis, name, descriptor);
      else Reflect.deleteProperty(globalThis, name);
    }
  }
}

function makePointerEvent(
  clientX: number,
  clientY: number,
  pointerId = 1,
  pointerType = "mouse",
  button = 0,
): {
  readonly clientX: number;
  readonly clientY: number;
  readonly pointerId: number;
  readonly pointerType: string;
  readonly button: number;
  readonly preventDefault: () => void;
} {
  return {
    clientX,
    clientY,
    pointerId,
    pointerType,
    button,
    preventDefault: (): void => {},
  };
}

void describe("InlineJuliaMap", () => {
  void it("coalesces pointer drag moves to at most one live emit per animation frame and flushes quick taps on release", () => {
    withMapHarness(({ frame, reticle, selected, raf }) => {
      // Secondary mouse clicks are ignored.
      frame.dispatch("pointerdown", makePointerEvent(220, 170, 1, "mouse", 2));
      assert.equal(raf.pendingCount(), 0);
      assert.equal(selected.length, 0);

      // Drag with 3 rapid moves in the same frame -> exactly 1 scheduled rAF & 1 live emit.
      frame.dispatch("pointerdown", makePointerEvent(100, 50, 7, "mouse", 0));
      assert.equal(frame.focusCount, 1);
      assert.equal(frame.capturedPointers.has(7), true);
      frame.dispatch("pointermove", makePointerEvent(160, 110, 7, "mouse", 0));
      frame.dispatch("pointermove", makePointerEvent(220, 170, 7, "mouse", 0));
      assert.equal(raf.pendingCount(), 1);
      assert.equal(selected.length, 0);
      assert.equal(reticle.styleProperties.get("--reticle-x"), "50.0000%");
      assert.equal(reticle.styleProperties.get("--reticle-y"), "50.0000%");

      raf.flushNext();
      assert.deepEqual(selected, [[MANDELBROT_MAP_CENTER_X, MANDELBROT_MAP_CENTER_Y]]);

      // Releasing without further movement does not duplicate the emit.
      frame.dispatch("pointerup", makePointerEvent(220, 170, 7, "mouse", 0));
      assert.equal(frame.capturedPointers.has(7), false);
      assert.equal(selected.length, 1);

      // Quick single touch tap commits immediately on pointerup and cancels the redundant rAF.
      frame.dispatch("pointerdown", makePointerEvent(100, 50, 9, "touch", 0));
      assert.equal(raf.pendingCount(), 1);
      // A second simultaneous touch does not hijack capture or overwrite the primary drag.
      frame.dispatch("pointerdown", makePointerEvent(220, 170, 10, "touch", 0));
      assert.equal(frame.capturedPointers.has(9), true);
      assert.equal(frame.capturedPointers.has(10), false);
      frame.dispatch("pointerup", makePointerEvent(100, 50, 9, "touch", 0));
      assert.equal(raf.pendingCount(), 0);
      assert.deepEqual(selected.at(-1), [-2.15, 1.4]);
    });
  });

  void it("supports 1-axis Arrow and Shift+Arrow fine nudging while preserving the untouched coordinate", () => {
    withMapHarness(({ map, frame, selected }) => {
      map.sync(-0.390540870218399, 0.156123456789123);

      let prevented = false;
      frame.dispatch("keydown", {
        key: "ArrowRight",
        shiftKey: false,
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        preventDefault: (): void => {
          prevented = true;
        },
      });
      assert.equal(prevented, true);
      assert.deepEqual(selected[0], [-0.380541, 0.156123456789123]);

      frame.dispatch("keydown", {
        key: "ArrowDown",
        shiftKey: true,
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        preventDefault: (): void => {},
      });
      assert.deepEqual(selected[1], [-0.380541, 0.155123]);

      // Modifier chords are ignored.
      frame.dispatch("keydown", {
        key: "ArrowLeft",
        shiftKey: false,
        ctrlKey: true,
        metaKey: false,
        altKey: false,
        preventDefault: (): void => {},
      });
      assert.equal(selected.length, 2);
    });
  });

  void it("reverts reticle on pointercancel, Escape, or hidden 0x0 rect and releases capture on cancelPending or abort", () => {
    withMapHarness(({ map, frame, reticle, selected, raf, abort }) => {
      const initialX = reticle.styleProperties.get("--reticle-x");

      frame.dispatch("pointerdown", makePointerEvent(100, 50, 3, "mouse", 0));
      assert.equal(reticle.styleProperties.get("--reticle-x"), "0.0000%");
      assert.equal(raf.pendingCount(), 1);

      frame.dispatch("pointercancel", makePointerEvent(100, 50, 3, "mouse", 0));
      assert.equal(raf.pendingCount(), 0);
      assert.equal(frame.capturedPointers.size, 0);
      assert.equal(selected.length, 0);
      assert.equal(reticle.styleProperties.get("--reticle-x"), initialX);

      // Escape while dragging cancels the drag, releases capture, restores reticle, and prevents default.
      frame.dispatch("pointerdown", makePointerEvent(100, 50, 6, "mouse", 0));
      let escapePrevented = false;
      frame.dispatch("keydown", {
        key: "Escape",
        shiftKey: false,
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        preventDefault: (): void => {
          escapePrevented = true;
        },
      });
      assert.equal(escapePrevented, true);
      assert.equal(raf.pendingCount(), 0);
      assert.equal(frame.capturedPointers.size, 0);
      assert.equal(selected.length, 0);
      assert.equal(reticle.styleProperties.get("--reticle-x"), initialX);

      // Hiding the map mid-drag (0x0 rect) aborts cleanly without emitting (-0.75, 0) fallback.
      frame.dispatch("pointerdown", makePointerEvent(100, 50, 8, "mouse", 0));
      frame.rectSize = { width: 0, height: 0 };
      frame.dispatch("pointermove", makePointerEvent(120, 70, 8, "mouse", 0));
      assert.equal(raf.pendingCount(), 0);
      assert.equal(frame.capturedPointers.size, 0);
      assert.equal(selected.length, 0);
      assert.equal(reticle.styleProperties.get("--reticle-x"), initialX);
      frame.rectSize = { width: 240, height: 240 };

      frame.dispatch("pointerdown", makePointerEvent(100, 50, 4, "mouse", 0));
      map.cancelPending();
      assert.equal(raf.pendingCount(), 0);
      assert.equal(frame.capturedPointers.size, 0);

      frame.dispatch("pointerdown", makePointerEvent(100, 50, 5, "mouse", 0));
      abort.abort();
      assert.equal(raf.pendingCount(), 0);
      assert.equal(frame.capturedPointers.size, 0);
      assert.equal(selected.length, 0);
    });
  });
});
