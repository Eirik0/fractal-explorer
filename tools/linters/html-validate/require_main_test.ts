import { describe, it } from "node:test";

import { createRuleValidator, expectInvalidHtml, expectValidHtml } from "./test_support.ts";

const validator = createRuleValidator("strict-html/require-main");

void describe("strict-html/require-main", () => {
  void it("allows documents containing a visible <main> landmark", () => {
    expectValidHtml(validator, '<!doctype html><html lang="en"><body><main></main></body></html>');
  });

  void it("rejects documents missing a <main> landmark or marking <main hidden>", () => {
    expectInvalidHtml(
      validator,
      '<!doctype html><html lang="en"><body><div></div></body></html>',
      /Document must contain a visible <main> element/u,
    );
    expectInvalidHtml(
      validator,
      '<!doctype html><html lang="en"><body><main hidden></main></body></html>',
      /Document must contain a visible <main> element/u,
    );
  });
});
