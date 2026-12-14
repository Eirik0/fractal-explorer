import assert from "node:assert/strict";
import { describe, it } from "node:test";

import projectPlugin from "./plugin.ts";

void describe("oxlint project plugin manifest", () => {
  void it("registers the project namespace and all custom AST rules", () => {
    assert.equal(projectPlugin.meta.name, "project");
    assert.deepEqual(Object.keys(projectPlugin.rules).toSorted(), [
      "class-encapsulation",
      "declaration-spacing",
      "identifier-case",
      "no-inline-style-attribute",
      "no-side-effect-assert",
      "pure-api-contract",
      "safe-url-sink",
    ]);
  });
});
