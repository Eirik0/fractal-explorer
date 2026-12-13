import assert from "node:assert/strict";

import { HtmlValidate } from "html-validate";

import strictHtmlPlugin from "./plugin.ts";

export function createRuleValidator(ruleId: string): HtmlValidate {
  return new HtmlValidate({
    root: true,
    plugins: [strictHtmlPlugin],
    rules: {
      [ruleId]: "error",
    },
  });
}

export function expectValidHtml(validator: HtmlValidate, markup: string): void {
  const report = validator.validateStringSync(markup);
  assert.equal(
    report.valid,
    true,
    `Expected valid HTML, got errors: ${report.results.flatMap(result => result.messages.map(m => m.message)).join("; ")}`,
  );
}

export function expectInvalidHtml(
  validator: HtmlValidate,
  markup: string,
  expectedMessagePattern: RegExp,
): void {
  const report = validator.validateStringSync(markup);
  assert.equal(report.valid, false, `Expected invalid HTML for: ${markup}`);
  const messages = report.results.flatMap(result => result.messages.map(m => m.message));
  assert.equal(
    messages.some(message => expectedMessagePattern.test(message)),
    true,
    `Expected an error matching ${String(expectedMessagePattern)}, got: ${messages.join("; ")}`,
  );
}
