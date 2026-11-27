import { describe, it } from "node:test";

import { RuleTester } from "oxlint/plugins-dev";

import { type OxlintRule } from "./ast.types.ts";

type TesterRule = Parameters<RuleTester["run"]>[1];

RuleTester.describe = (text: string, callback: () => void): void => {
  void describe(text, callback);
};

RuleTester.it = (text: string, callback: () => void): void => {
  void it(text, callback);
};

export function testOxlintRule<TOptions extends readonly unknown[]>(
  ruleName: string,
  rule: OxlintRule<TOptions>,
  tests: RuleTester.TestCases,
): void {
  const tester = new RuleTester({
    languageOptions: {
      sourceType: "module",
      parserOptions: {
        lang: "ts",
      },
    },
  });
  tester.run(ruleName, rule as unknown as TesterRule, tests);
}
