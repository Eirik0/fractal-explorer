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
        const MASK_BITS = 16n;
        const DEFAULT_CX = -0.8;
        const LABEL = "Mandelbrot";
        export const ENABLED = true;
        const INITIAL_STOPS = [1, 2, 3];
        const sendResize = (): void => {};
      `,
    },
    {
      name: "allows strictCamelCase functions, catch bindings, variables, and parameters with optional leading underscore",
      code: `
        function computeDelta(mouseX: number, _unusedEvent: Event): number {
          const nextRow1 = mouseX + 1;
          const [_skipped, secondValue] = [1, 2];
          try {
            return nextRow1 + secondValue;
          } catch (_ignoredError) {
            return 0;
          }
        }
      `,
    },
    {
      name: "allows strictCamelCase members and private identifiers with trailing underscore",
      code: `
        class Swatch {
          #bgColor_ = "#000000";
          public updateSwatch_(): void {
            void this.#bgColor_;
          }
        }
        const proxy = { "/ws": "ws://127.0.0.1:3000", changeOrigin: true };
      `,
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
      name: "rejects non-UPPER_CASE top-level primitive constants including bigint",
      code: "const defaultSteps = 256; const maskBits = 16n;",
      errors: [
        { message: /Top-level primitive constant 'defaultSteps' must use UPPER_CASE/u },
        { message: /Top-level primitive constant 'maskBits' must use UPPER_CASE/u },
      ],
    },
    {
      name: "rejects consecutive uppercase acronyms in functions, function expressions, parameters, and catch clauses",
      code: `
        function parseHTML(targetURL: string): void {
          const formatJSON = function serializeXML(): void {};
          try {
            const httpURL = targetURL;
            void formatJSON;
            void httpURL;
          } catch (HTTP_ERR) {
            void HTTP_ERR;
          }
        }
      `,
      errors: [
        { message: /Function 'parseHTML' must use strictCamelCase/u },
        { message: /Parameter 'targetURL' must use strictCamelCase/u },
        { message: /Variable 'formatJSON' must use strictCamelCase/u },
        { message: /Function 'serializeXML' must use strictCamelCase/u },
        { message: /Variable 'httpURL' must use strictCamelCase/u },
        { message: /Parameter 'HTTP_ERR' must use strictCamelCase/u },
      ],
    },
    {
      name: "rejects static class properties and methods",
      code: "class Swatch { public static readonly MAX_COUNT_ = 10; public static reset_(): void {} }",
      errors: [{ message: /Static member 'MAX_COUNT_' is forbidden/u }, { message: /Static member 'reset_' is forbidden/u }],
    },
    {
      name: "rejects non-strictCamelCase private identifiers",
      code: "class Swatch { #bad_name_ = 1; }",
      errors: [{ message: /Member 'bad_name_' must use strictCamelCase/u }],
    },
    {
      name: "rejects snake_case object literal properties by default",
      code: "const options = { drop_console: true };",
      errors: [{ message: /Member 'drop_console' must use strictCamelCase/u }],
    },
    {
      name: "rejects PascalCase object literal properties",
      code: "const visitors = { CallExpression(): void {} };",
      errors: [{ message: /Member 'CallExpression' must use strictCamelCase/u }],
    },
  ],
});
