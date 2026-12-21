import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { withPatchedGlobals } from "./global_patch.ts";

void describe("withPatchedGlobals", () => {
  void it("restores injected and overridden globals even when the callback rejects", async () => {
    const key = "__bundleSmokeGlobalPatchProbe";
    const existingKey = "__bundleSmokeExistingGlobalProbe";
    const globals = globalThis as Record<string, unknown>;
    Object.defineProperty(globals, existingKey, {
      value: "before",
      configurable: true,
      writable: true,
    });

    try {
      assert.equal(key in globals, false);
      await assert.rejects(
        withPatchedGlobals(
          [
            [key, "temporary"],
            [existingKey, "during"],
          ],
          () => Promise.reject(new Error("boom")),
        ),
        /boom/u,
      );
      assert.equal(key in globals, false);
      assert.equal(globals[existingKey], "before");
    } finally {
      Reflect.deleteProperty(globals, existingKey);
    }
  });
});
