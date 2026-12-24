import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { createMarqueeOverlay } from "./marquee_dom.ts";
import { FakeDomElement, withFakeDocument } from "./testing/fake_dom.ts";

void describe("marquee_dom", () => {
  void it("mounts a hidden dual marquee overlay inside #viewport-stage and updates CSP-safe CSS custom properties", () => {
    withFakeDocument(() => {
      const stage = new FakeDomElement("div");
      const overlay = createMarqueeOverlay(stage as unknown as HTMLElement);

      assert.equal(stage.children.length, 1);
      const root = stage.children[0];
      assert.ok(root);
      assert.equal(root.classList.has("marquee-overlay"), true);
      assert.equal(root.classList.has("hidden"), true);
      assert.equal(root.attributes.get("aria-hidden"), "true");
      assert.equal(root.children.length, 2);
      assert.equal(root.children[0]?.classList.has("marquee-frame"), true);
      assert.equal(root.children[1]?.classList.has("marquee-selection"), true);

      overlay.show(
        { left: 100, top: 80, width: 200, height: 100 },
        { left: 100, top: 55, width: 200, height: 150 },
      );
      assert.equal(root.classList.has("hidden"), false);
      assert.equal(root.styleProperties.get("--marquee-selection-left"), "100px");
      assert.equal(root.styleProperties.get("--marquee-selection-top"), "80px");
      assert.equal(root.styleProperties.get("--marquee-selection-width"), "200px");
      assert.equal(root.styleProperties.get("--marquee-selection-height"), "100px");
      assert.equal(root.styleProperties.get("--marquee-frame-left"), "100px");
      assert.equal(root.styleProperties.get("--marquee-frame-top"), "55px");
      assert.equal(root.styleProperties.get("--marquee-frame-width"), "200px");
      assert.equal(root.styleProperties.get("--marquee-frame-height"), "150px");

      overlay.hide();
      assert.equal(root.classList.has("hidden"), true);

      overlay.dispose();
      assert.equal(root.removed, true);
    });
  });
});
