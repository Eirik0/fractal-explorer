import assert from "node:assert/strict";
import { describe, it } from "node:test";

import strictHtmlPlugin from "./plugin.ts";

void describe("html-validate strict-html plugin manifest", () => {
  void it("registers the strict-html namespace and all custom HTML rules", () => {
    assert.equal(strictHtmlPlugin.name, "strict-html");
    assert.deepEqual(Object.keys(strictHtmlPlugin.rules ?? {}).toSorted(), [
      "strict-html/attr-sorted",
      "strict-html/no-inline-script",
      "strict-html/require-main",
    ]);
  });
});
