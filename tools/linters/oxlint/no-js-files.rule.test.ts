import { noJavaScriptFilesRule } from "./no-js-files.rule.ts";
import { testOxlintRule } from "./test.utils.ts";

testOxlintRule("project/no-js-files", noJavaScriptFilesRule, {
  valid: [
    {
      name: "allows .ts source and test files",
      filename: "src/main.ts",
      code: "export const VERSION = 1;",
    },
    {
      name: "allows nested .test.ts files",
      filename: "src/frame.decoder.test.ts",
      code: "export const VERSION = 1;",
    },
  ],
  invalid: [
    {
      name: "rejects .js and .jsx files",
      filename: "dir.ts/legacy.js",
      code: "export const VERSION = 1;",
      errors: [{ message: /only TypeScript \(\.ts\) files are allowed/u }],
    },
    {
      name: "rejects .mjs and .cjs files",
      filename: "config.mjs",
      code: "export default {};",
      errors: [{ message: /only TypeScript \(\.ts\) files are allowed/u }],
    },
    {
      name: "rejects .mts and .cts files",
      filename: "tools/script.mts",
      code: "export const VERSION = 1;",
      errors: [{ message: /only TypeScript \(\.ts\) files are allowed/u }],
    },
    {
      name: "rejects .tsx files",
      filename: "src/Component.tsx",
      code: "export const VERSION = 1;",
      errors: [{ message: /only TypeScript \(\.ts\) files are allowed/u }],
    },
  ],
});
