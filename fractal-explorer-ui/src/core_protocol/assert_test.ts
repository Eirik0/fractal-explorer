import assertStrict from "node:assert/strict";
import { describe, it } from "node:test";

import { assert } from "./assert.ts";

void describe("assert", () => {
  void it("allows truthy conditions and throws default or custom messages on falsy values", () => {
    assert(true);
    assert(1, "non-zero is truthy");

    assertStrict.throws(() => {
      assert(false);
    }, /^Error: Assertion failed$/u);

    assertStrict.throws(() => {
      assert(0, "Width must be positive");
    }, /^Error: Width must be positive$/u);
  });
});
