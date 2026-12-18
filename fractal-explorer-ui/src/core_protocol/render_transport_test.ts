import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { nextClientSeq } from "./render_transport.ts";

void describe("RenderTransport sequence helpers", () => {
  void it("advances u32 sequence numbers monotonically and skips zero on wraparound", () => {
    assert.equal(nextClientSeq(0), 1);
    assert.equal(nextClientSeq(1), 2);
    assert.equal(nextClientSeq(0xffff_fffe), 0xffff_ffff);
    assert.equal(nextClientSeq(0xffff_ffff), 1);
  });
});
