import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { createDiagnosticsPanelDom } from "./diagnostics_panel_dom.ts";
import { formatRenderStatus } from "./render_status_format.ts";

const MANDELBROT_SPAN = 3.1;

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

  public id = "";
  public textContent = "";
  public scrollTop = 0;
  public tabIndex = -1;
  public setPropertyCalls = 0;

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

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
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
        || child.tagName === selector.toUpperCase()
      ) {
        out.push(child);
      }
      out.push(...child.querySelectorAll(selector));
    }
    return out;
  }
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

void describe("diagnostics_panel_dom", () => {
  void it("defers DOM updates while closed, flushes lazily on open, dirty-checks pass updates, and preserves scroll position", () => {
    withFakeDom(() => {
      const diagnostics = createDiagnosticsPanelDom();
      const panel = diagnostics.panel as unknown as FakeNode;
      const body = requireNode(panel, ".diagnostics-body");
      const center = requireNode(panel, ".diagnostics-center");
      const scale = requireNode(panel, ".diagnostics-scale");
      const rotation = requireNode(panel, ".diagnostics-rotation");
      const resolution = requireNode(panel, ".diagnostics-resolution");
      const renderStatus = requireNode(panel, ".diagnostics-render-status");
      const passesList = requireNode(panel, ".diagnostics-passes");

      assert.equal(panel.tagName, "SECTION");
      assert.equal(panel.id, "diagnostics-panel");
      assert.equal(panel.attributes.get("aria-label"), "Diagnostics");
      assert.equal(panel.classList.has("hidden"), true);
      assert.equal(body.tabIndex, 0);
      assert.equal(body.attributes.get("role"), "group");
      assert.equal(body.attributes.get("aria-label"), "Diagnostics details");
      assert.deepEqual(
        panel.querySelectorAll("legend").map(legend => legend.textContent),
        ["Viewport", "Render"],
      );
      assert.equal(panel.querySelector(".diagnostics-row-stacked"), undefined);
      assert.equal(center.textContent, "—");
      assert.equal(scale.textContent, "—");
      assert.equal(rotation.textContent, "—");
      assert.equal(resolution.textContent, "—");
      assert.equal(renderStatus.textContent, "Idle");
      assert.equal(passesList.classList.has("hidden"), true);

      // Updates while closed buffer only the latest snapshot with zero DOM mutations.
      const enabledPasses = (1 << 5) | (1 << 6) | (1 << 7);
      const activeSnapshot = {
        progress: {
          phase: "progress",
          active: true,
          passIndex: 6,
          completedPasses: 1 << 5,
          enabledPasses,
          passProgress: [0, 0, 0, 0, 0, 255, 128, 0, 0, 0, 0, 0, 0],
        },
        viewport: {
          pose: {
            centerX: -0.743_642_858_7,
            centerY: -0.131_826_121_8,
            scaleInv: 6.0e-6 / 1_920,
            rotation: 0.35,
          },
          width: 1_920,
          height: 1_080,
        },
      } as const;
      diagnostics.setRenderStatus(formatRenderStatus(activeSnapshot));
      assert.equal(center.textContent, "—");
      assert.equal(renderStatus.textContent, "Idle");
      assert.equal(passesList.classList.has("hidden"), true);

      // Opening flushes the latest buffered snapshot immediately.
      diagnostics.onAfterOpen();
      assert.equal(center.textContent, "-0.74364286 - 0.13182612i");
      assert.equal(scale.textContent, "4.5×10⁻⁶");
      assert.equal(rotation.textContent, "20.1°");
      assert.equal(resolution.textContent, "1920 × 1080");
      assert.match(renderStatus.textContent, /1\/4 → 1x$/u);
      assert.equal(passesList.classList.has("hidden"), false);

      const initialPassNodes = passesList.querySelectorAll(".diagnostics-pass");
      assert.equal(initialPassNodes.length, 3);
      assert.deepEqual(
        initialPassNodes.map(node => ({
          label: requireNode(node, ".diagnostics-pass-label").textContent,
          percent: requireNode(node, ".diagnostics-pass-percent").textContent,
          progress: node.styles.get("--pass-progress"),
          complete: node.classList.has("complete"),
          active: node.classList.has("active"),
        })),
        [
          { label: "1/4", percent: "100%", progress: "100.0%", complete: true, active: false },
          { label: "1x", percent: "50%", progress: "50.2%", complete: false, active: true },
          { label: "4x", percent: "0%", progress: "0.0%", complete: false, active: false },
        ],
      );

      // Advancing only pass 6 while open writes --pass-progress only to the changed tier node.
      const beforeTickWrites = initialPassNodes.map(node => node.setPropertyCalls);
      diagnostics.setRenderStatus(
        formatRenderStatus({
          ...activeSnapshot,
          progress: {
            ...activeSnapshot.progress,
            passProgress: [0, 0, 0, 0, 0, 255, 192, 0, 0, 0, 0, 0, 0],
          },
        }),
      );
      assert.deepEqual(
        initialPassNodes.map(node => node.setPropertyCalls),
        [beforeTickWrites[0], (beforeTickWrites[1] ?? 0) + 1, beforeTickWrites[2]],
      );

      // Settled update with the same enabled pass count reconciles existing badge nodes in place.
      diagnostics.setRenderStatus(
        formatRenderStatus({
          progress: {
            phase: "progress",
            active: false,
            passIndex: 7,
            completedPasses: enabledPasses,
            enabledPasses,
            passProgress: [0, 0, 0, 0, 0, 255, 255, 255, 0, 0, 0, 0, 0],
          },
          viewport: {
            pose: {
              centerX: -0.6,
              centerY: 0,
              scaleInv: MANDELBROT_SPAN / 1_000,
              rotation: 0,
            },
            width: 1_000,
            height: 1_000,
          },
        }),
      );
      assert.equal(center.textContent, "-0.600 + 0.000i");
      assert.equal(scale.textContent, "3.10");
      assert.equal(rotation.textContent, "0.0°");
      assert.equal(resolution.textContent, "1000 × 1000");
      assert.equal(renderStatus.textContent, "Ready at 4x");
      const reconciledPassNodes = passesList.querySelectorAll(".diagnostics-pass");
      assert.equal(reconciledPassNodes.length, 3);
      assert.equal(reconciledPassNodes[0], initialPassNodes[0]);
      assert.equal(
        reconciledPassNodes.every(
          node =>
            node.classList.has("complete")
            && !node.classList.has("active")
            && node.styles.get("--pass-progress") === "100.0%",
        ),
        true,
      );

      // Closing saves scrollTop and suppresses live DOM writes until reopened.
      body.scrollTop = 96;
      diagnostics.onBeforeClose();
      body.scrollTop = 0;

      // Empty progress arriving while closed defers clearing until onAfterOpen().
      diagnostics.setRenderStatus(
        formatRenderStatus({
          progress: { phase: "empty", active: true },
        }),
      );
      assert.equal(center.textContent, "-0.600 + 0.000i");
      assert.equal(passesList.classList.has("hidden"), false);

      diagnostics.onAfterOpen();
      assert.equal(center.textContent, "—");
      assert.equal(scale.textContent, "—");
      assert.equal(rotation.textContent, "—");
      assert.equal(resolution.textContent, "—");
      assert.equal(renderStatus.textContent, "Rendering");
      assert.equal(passesList.classList.has("hidden"), true);
      assert.equal(body.scrollTop, 96);
    });
  });
});
