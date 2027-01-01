import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { PASS_LABELS, PASS_SPECS } from "./pass_labels.ts";
import { PASS_COUNT } from "./protocol_api.ts";

void describe("PASS_LABELS", () => {
  void it("matches emitted Rust PASS_COUNT and progressive pass schedule endpoints", () => {
    assert.equal(PASS_LABELS.length, PASS_COUNT);
    assert.equal(PASS_LABELS[0], "1/4096");
    assert.equal(PASS_SPECS[0]?.step, 64);
    assert.equal(PASS_LABELS[1], "1/1024");
    assert.equal(PASS_SPECS[1]?.step, 32);
    assert.equal(PASS_LABELS[6], "1x");
    assert.equal(PASS_SPECS[6]?.step, 1);
    assert.equal(PASS_LABELS[PASS_COUNT - 1], "4096x");
    assert.equal(PASS_SPECS[PASS_COUNT - 1]?.step, 1);
  });
});
