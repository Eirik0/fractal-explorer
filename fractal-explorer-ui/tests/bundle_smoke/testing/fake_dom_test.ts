import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { FakeElement, buildMinimalDom } from "./fake_dom.ts";

void describe("FakeElement DOM shim", () => {
  void it("maintains parent links across append, before, remove, and replaceChildren", () => {
    const root = new FakeElement("div");
    const first = new FakeElement("span");
    const second = new FakeElement("button");
    const inserted = new FakeElement("input");

    root.append(first, "raw-text", second);
    assert.deepEqual(root.children, [first, second]);
    assert.equal(first.parent, root);
    assert.equal(second.parent, root);

    second.before(inserted);
    assert.deepEqual(root.children, [first, inserted, second]);
    assert.equal(inserted.parent, root);

    first.remove();
    assert.equal(first.parent, undefined);
    assert.deepEqual(root.children, [inserted, second]);

    const replacement = new FakeElement("section");
    root.replaceChildren(replacement);
    assert.equal(inserted.parent, undefined);
    assert.equal(second.parent, undefined);
    assert.equal(replacement.parent, root);
    assert.deepEqual(root.children, [replacement]);
  });

  void it("matches simple id, class, and tag selectors and fails loudly on compound selectors", () => {
    const { documentRoot } = buildMinimalDom();
    assert.equal(documentRoot.querySelector("#settings-pane")?.id, "settings-pane");
    assert.equal(documentRoot.querySelectorAll(".tab-button").length, 5);
    assert.equal(documentRoot.querySelectorAll("canvas").length, 2);

    assert.throws(
      () => documentRoot.querySelector("div > button"),
      /Unsupported FakeElement selector/u,
    );
    assert.throws(
      () => documentRoot.querySelector("[data-tab-target]"),
      /Unsupported FakeElement selector/u,
    );
    assert.throws(
      () => documentRoot.querySelector("button.tab-button"),
      /Unsupported FakeElement selector/u,
    );
  });

  void it("toggles classList tokens with optional force flag and dispatches listeners", () => {
    const button = new FakeElement("button");
    assert.equal(button.classList.toggle("active"), true);
    assert.equal(button.classList.has("active"), true);
    assert.equal(button.classList.toggle("active", true), true);
    assert.equal(button.classList.toggle("active", false), false);
    assert.equal(button.classList.has("active"), false);

    const events: unknown[] = [];
    button.addEventListener("click", event => {
      events.push(event);
    });
    button.dispatch("click", { detail: 1 });
    assert.deepEqual(events, [{ detail: 1 }]);

    const dialog = new FakeElement("dialog");
    let closedCount = 0;
    dialog.addEventListener("close", () => {
      closedCount += 1;
    });
    dialog.showModal();
    assert.equal(dialog.open, true);
    dialog.close();
    assert.equal(dialog.open, false);
    assert.equal(closedCount, 1);
    dialog.focus();

    const image = new FakeElement("img");
    assert.equal(image.getAttribute("src"), undefined);
    image.setAttribute("loading", "lazy");
    image.setAttribute("src", "./preset.png");
    assert.equal(image.getAttribute("loading"), "lazy");
    assert.equal(image.getAttribute("src"), "./preset.png");
    image.removeAttribute("loading");
    assert.equal(image.getAttribute("loading"), undefined);
  });
});
