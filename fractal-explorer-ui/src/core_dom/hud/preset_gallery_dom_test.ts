import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  type PresetDescriptor,
} from "../../core_protocol/protocol_api.ts";
import {
  PRESET_THUMBNAIL_HEIGHT,
  PRESET_THUMBNAIL_WIDTH,
  createPresetGalleryDom,
} from "./preset_gallery_dom.ts";

class FakeDomNode {
  public readonly tagName: string;
  public readonly children: FakeDomNode[] = [];
  public readonly attributes = new Map<string, string>();
  public readonly attributeOrder: string[] = [];
  public readonly dataset: Record<string, string | undefined> = {};
  public readonly listeners = new Map<string, Set<() => void>>();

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

  public id = "";
  public type = "";
  public textContent = "";
  public ariaLabel = "";
  public alt = "";
  public decoding = "";
  public draggable = false;
  public width = 0;
  public height = 0;
  public scrollTop = 0;

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public append(...nodes: FakeDomNode[]): void {
    this.children.push(...nodes);
  }

  public setAttribute(name: string, value: string): void {
    this.attributeOrder.push(name);
    this.attributes.set(name, value);
  }

  public addEventListener(
    eventType: string,
    listener: () => void,
    options?: AddEventListenerOptions,
  ): void {
    const bucket = this.listeners.get(eventType) ?? new Set<() => void>();
    bucket.add(listener);
    this.listeners.set(eventType, bucket);
    options?.signal?.addEventListener("abort", () => {
      bucket.delete(listener);
    });
  }

  public dispatch(eventType: string): void {
    for (const listener of this.listeners.get(eventType) ?? []) {
      listener();
    }
  }

  public findAllByTag(tagName: string): FakeDomNode[] {
    const target = tagName.toUpperCase();
    const matches: FakeDomNode[] = [];
    for (const child of this.children) {
      if (child.tagName === target) matches.push(child);
      matches.push(...child.findAllByTag(target));
    }
    return matches;
  }

  public findAllByClass(className: string): FakeDomNode[] {
    const matches: FakeDomNode[] = [];
    for (const child of this.children) {
      if (child.classList.has(className)) matches.push(child);
      matches.push(...child.findAllByClass(className));
    }
    return matches;
  }
}

const SAMPLE_PRESETS: readonly PresetDescriptor[] = [
  {
    id: "seahorse_valley",
    name: "Seahorse Valley",
    subtitle: "Cusp spirals",
    fractal: { fractal: FRACTAL_MANDELBROT },
    view: { centerX: -0.745_428, centerY: 0.113_009, span: 6.0e-4, rotation: 0 },
  },
  {
    id: "julia_golden_siegel",
    name: "Golden Siegel Disk",
    subtitle: "Golden mean rotation",
    fractal: {
      fractal: FRACTAL_JULIA,
      cx: -0.390_540_870_218_400_06,
      cy: -0.586_787_907_346_968_7,
    },
    view: { centerX: 0, centerY: 0, span: 3.0, rotation: 0 },
  },
];

function withFakeDocument(run: () => void): void {
  const savedDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  Object.defineProperty(globalThis, "document", {
    configurable: true,
    writable: true,
    value: { createElement: (tag: string): FakeDomNode => new FakeDomNode(tag) },
  });
  try {
    run();
  } finally {
    if (savedDocument) {
      Object.defineProperty(globalThis, "document", savedDocument);
    } else {
      Reflect.deleteProperty(globalThis, "document");
    }
  }
}

void describe("createPresetGalleryDom", () => {
  void it("builds accessible panel and sets loading=lazy prior to safe thumbnail src URLs", () => {
    withFakeDocument(() => {
      const gallery = createPresetGalleryDom({
        presets: SAMPLE_PRESETS,
        onSelectPreset: () => {},
        onClose: () => {},
      });
      const panel = gallery.panel as unknown as FakeDomNode;
      const [grid] = panel.findAllByClass("preset-grid");
      assert.ok(grid);

      assert.equal(panel.id, "presets-panel");
      assert.equal(grid.classList.has("preset-grid"), true);
      assert.equal(panel.classList.has("hidden"), true);
      assert.equal(panel.attributes.get("aria-labelledby"), "presets-panel-title");

      const [firstImage, secondImage] = panel.findAllByTag("IMG");
      assert.ok(firstImage && secondImage);
      assert.match(
        firstImage.attributes.get("src") ?? "",
        /\/presets\/mandelbrot\/seahorse_valley\.png$/u,
      );
      assert.match(
        secondImage.attributes.get("src") ?? "",
        /\/presets\/julia\/julia_golden_siegel\.png$/u,
      );
      assert.equal(firstImage.width, PRESET_THUMBNAIL_WIDTH);
      assert.equal(firstImage.height, PRESET_THUMBNAIL_HEIGHT);
      assert.equal(firstImage.attributes.get("aria-hidden"), "true");
      assert.equal(firstImage.attributes.get("loading"), "lazy");
      assert.equal(firstImage.draggable, false);
      assert.ok(
        firstImage.attributeOrder.indexOf("loading") < firstImage.attributeOrder.indexOf("src"),
        "loading=lazy must be set before src so Gecko and WebKit defer fetches",
      );
    });
  });

  void it("filters cards by family, resets grid scroll, stays open on preset click, and honors AbortSignal", () => {
    withFakeDocument(() => {
      const abort = new AbortController();
      const selectedPresets: PresetDescriptor[] = [];
      let closeCount = 0;

      const gallery = createPresetGalleryDom({
        presets: SAMPLE_PRESETS,
        onSelectPreset: preset => {
          selectedPresets.push(preset);
        },
        onClose: () => {
          closeCount += 1;
        },
        signal: abort.signal,
      });
      const panel = gallery.panel as unknown as FakeDomNode;
      const [grid] = panel.findAllByClass("preset-grid");
      assert.ok(grid);

      const [allFilter, mandelbrotFilter, juliaFilter] =
        panel.findAllByClass("preset-filter-button");
      const [mandelbrotCard, juliaCard] = panel.findAllByClass("preset-card");
      const [closeButton] = panel.findAllByClass("panel-close");
      assert.ok(allFilter && mandelbrotFilter && juliaFilter);
      assert.ok(mandelbrotCard && juliaCard && closeButton);

      assert.equal(allFilter.attributes.get("aria-pressed"), "true");
      assert.equal(mandelbrotFilter.attributes.get("aria-pressed"), "false");

      grid.scrollTop = 180;
      gallery.saveScroll();
      grid.scrollTop = 0;
      gallery.restoreScroll();
      assert.equal(grid.scrollTop, 180);

      mandelbrotFilter.dispatch("click");
      assert.equal(allFilter.attributes.get("aria-pressed"), "false");
      assert.equal(mandelbrotFilter.attributes.get("aria-pressed"), "true");
      assert.equal(mandelbrotCard.classList.has("hidden"), false);
      assert.equal(juliaCard.classList.has("hidden"), true);
      assert.equal(grid.scrollTop, 0);
      // Filter changes reset both live and saved scroll position.
      grid.scrollTop = 99;
      gallery.restoreScroll();
      assert.equal(grid.scrollTop, 0);

      juliaFilter.dispatch("click");
      assert.equal(juliaFilter.attributes.get("aria-pressed"), "true");
      assert.equal(mandelbrotCard.classList.has("hidden"), true);
      assert.equal(juliaCard.classList.has("hidden"), false);

      // Selecting a preset invokes onSelectPreset without invoking onClose.
      juliaCard.dispatch("click");
      assert.deepEqual(selectedPresets, [SAMPLE_PRESETS[1]]);
      assert.equal(closeCount, 0);

      allFilter.dispatch("click");
      assert.equal(mandelbrotCard.classList.has("hidden"), false);
      assert.equal(juliaCard.classList.has("hidden"), false);

      closeButton.dispatch("click");
      assert.equal(closeCount, 1);

      abort.abort();
      mandelbrotCard.dispatch("click");
      closeButton.dispatch("click");
      assert.equal(selectedPresets.length, 1);
      assert.equal(closeCount, 1);
    });
  });
});
