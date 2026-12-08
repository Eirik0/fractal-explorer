import { noSideEffectAssertRule } from "./no-side-effect-assert.rule.ts";
import { testOxlintRule } from "./test.utils.ts";

testOxlintRule("project/no-side-effect-assert", noSideEffectAssertRule, {
  valid: [
    {
      name: "allows pure identifiers, pure built-in static predicates, comparisons, and template literals inside assert",
      code: `
        const canvas = document.querySelector("#canvas");
        assert(canvas && items.length > 0, \`Missing canvas for \${viewId}\`);
        assert(Number.isFinite(scale) && Number.isSafeInteger(count) && Array.isArray(items) && Object.is(a, b));
      `,
    },
    {
      name: "ignores node:assert/strict and non-assert.ts imports",
      code: `
        import assert from "node:assert/strict";
        import { assert as externalAssert } from "some-test-lib";
        assert(computeValue());
        externalAssert(computeValue());
      `,
    },
    {
      name: "ignores calls to functions other than assert",
      code: "console.log(computeValue()); helper.assert(computeValue());",
    },
  ],
  invalid: [
    {
      name: "rejects function or DOM query calls inside assert condition",
      code: 'assert(document.querySelector("#canvas"), "Missing canvas");',
      errors: [{ message: /Side-effecting expressions are forbidden inside assert/u }],
    },
    {
      name: "rejects mutating update and assignment expressions inside assert",
      code: "assert(++counter > 0); assert((cached = nextValue));",
      errors: [
        { message: /Side-effecting expressions are forbidden inside assert/u },
        { message: /Side-effecting expressions are forbidden inside assert/u },
      ],
    },
    {
      name: "rejects function calls in the message argument of assert",
      code: "assert(isReady, formatErrorMessage());",
      errors: [{ message: /Side-effecting expressions are forbidden inside assert/u }],
    },
    {
      name: "rejects side-effecting calls nested inside pure built-in static predicates",
      code: "assert(Number.isFinite(computeNextValue()));",
      errors: [{ message: /Side-effecting expressions are forbidden inside assert/u }],
    },
    {
      name: "rejects side effects inside optional-chained, aliased, or namespace-imported assert calls",
      code: `
        import { assert as check } from "./assert.ts";
        import * as AssertModule from "../assert.ts";
        assert?.(computeValue());
        check(computeValue());
        AssertModule.assert(computeValue());
      `,
      errors: [
        { message: /Side-effecting expressions are forbidden inside assert/u },
        { message: /Side-effecting expressions are forbidden inside assert/u },
        { message: /Side-effecting expressions are forbidden inside assert/u },
      ],
    },
  ],
});
