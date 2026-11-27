import { identifierCaseRule } from "./identifier-case.rule.ts";
import { testOxlintRule } from "./test.utils.ts";

testOxlintRule("project/identifier-case", identifierCaseRule, {
  valid: [
    {
      name: "allows PascalCase classes, interfaces, type aliases, and type parameters",
      code: `
        interface PaletteEntry<TValue> {
          value_: TValue;
        }
        type ColorTuple = [number, number, number];
        class FractalController<TItem> {}
      `,
    },
    {
      name: "allows UPPER_CASE top-level primitive constants and camelCase/UPPER_CASE non-primitive constants",
      code: `
        const MAX_STEPS = 256;
        const DEFAULT_CX = -0.8;
        const LABEL = "Mandelbrot";
        export const ENABLED = true;
        const INITIAL_STOPS = [1, 2, 3];
        const sendResize = (): void => {};
      `,
    },
    {
      name: "allows strictCamelCase functions, variables, and parameters with optional leading underscore",
      code: `
        function computeDelta(mouseX: number, _unusedEvent: Event): number {
          const nextRow1 = mouseX + 1;
          const [_skipped, secondValue] = [1, 2];
          return nextRow1 + secondValue;
        }
      `,
    },
    {
      name: "allows strictCamelCase members with trailing underscore and UPPER_CASE static readonly fields",
      code: `
        class Swatch {
          public static readonly MAX_COUNT_ = 10;
          private bgColor_ = "#000000";
          public updateSwatch_(): void {}
        }
        const proxy = { "/api": "http://127.0.0.1:3000", changeOrigin: true };
      `,
    },
    {
      name: "allows PascalCase object literal methods when allowObjectLiteralPascalCase is enabled",
      options: [{ allowObjectLiteralPascalCase: true }],
      code: "const visitors = { CallExpression(): void {}, normalHelper(): void {} };",
    },
  ],
  invalid: [
    {
      name: "rejects non-PascalCase class and interface names",
      code: "class fractal_client {} interface badInterface {}",
      errors: [
        { message: /Type or class 'fractal_client' must use PascalCase/u },
        { message: /Type or class 'badInterface' must use PascalCase/u },
      ],
    },
    {
      name: "rejects non-UPPER_CASE top-level primitive constants",
      code: "const defaultSteps = 256;",
      errors: [{ message: /Top-level primitive constant 'defaultSteps' must use UPPER_CASE/u }],
    },
    {
      name: "rejects consecutive uppercase acronyms in strictCamelCase identifiers",
      code: "function parseHTML(targetURL: string): void { const httpURL = targetURL; }",
      errors: [
        { message: /Function 'parseHTML' must use strictCamelCase/u },
        { message: /Parameter 'targetURL' must use strictCamelCase/u },
        { message: /Variable 'httpURL' must use strictCamelCase/u },
      ],
    },
    {
      name: "rejects snake_case object literal properties by default",
      code: "const options = { drop_console: true };",
      errors: [{ message: /Member 'drop_console' must use strictCamelCase/u }],
    },
    {
      name: "rejects PascalCase object literal properties when allowObjectLiteralPascalCase is false",
      code: "const visitors = { CallExpression(): void {} };",
      errors: [{ message: /Member 'CallExpression' must use strictCamelCase/u }],
    },
  ],
});
