import { noTypeScriptEnumRule } from "./no-ts-enum.rule.ts";
import { testOxlintRule } from "./test.utils.ts";

testOxlintRule("project/no-ts-enum", noTypeScriptEnumRule, {
  valid: [
    {
      name: "allows primitive constants and typeof union types",
      code: `
        export const JULIA = "0";
        export const MANDELBROT = "1";
        export type FractalType = typeof JULIA | typeof MANDELBROT;
      `,
    },
  ],
  invalid: [
    {
      name: "rejects standard TypeScript enums",
      code: "enum FractalKind { Julia, Mandelbrot }",
      errors: [{ message: /TypeScript enums are forbidden/u }],
    },
    {
      name: "rejects const TypeScript enums",
      code: "const enum MessageKind { Resize = 0 }",
      errors: [{ message: /TypeScript enums are forbidden/u }],
    },
  ],
});
