import { describe, it } from "node:test";

import { createRuleValidator, expectInvalidHtml, expectValidHtml } from "./test.utils.ts";

const validator = createRuleValidator("strict-html/require-main");

void describe("strict-html/require-main", () => {
  void it("allows documents containing a <main> landmark", () => {
    expectValidHtml(validator, '<!doctype html><html lang="en"><body><main></main></body></html>');
  });

  void it("rejects documents missing a <main> landmark", () => {
    expectInvalidHtml(
      validator,
      '<!doctype html><html lang="en"><body><div></div></body></html>',
      /Document must contain a <main> element/u,
    );
  });
});
