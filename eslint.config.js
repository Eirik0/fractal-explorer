import eslintJs from "@eslint/js";
import { defineConfig } from "eslint/config";
import eslintConfigPrettier from "eslint-config-prettier";
import simpleImportSort from "eslint-plugin-simple-import-sort";
import eslintPluginUnicorn from "eslint-plugin-unicorn";
import globals from "globals";
import tseslint from "typescript-eslint";

// Unused variables are allowed when prefixed with an underscore. This matches the behavior of the TypeScript compiler (tsc).
const UNUSED_IGNORE_PATTERN = "^_";
const unusedVariablesConfig = [
  "warn",
  {
    args: "all",
    argsIgnorePattern: UNUSED_IGNORE_PATTERN,
    caughtErrors: "all",
    caughtErrorsIgnorePattern: UNUSED_IGNORE_PATTERN,
    destructuredArrayIgnorePattern: UNUSED_IGNORE_PATTERN,
    varsIgnorePattern: UNUSED_IGNORE_PATTERN,
    ignoreRestSiblings: true,
    reportUsedIgnorePattern: true,
  },
];

// Naming conventions are optimized for property mangling. A trailing underscore is required generally, but is prohibited for API definitions.
const classAndTypeMembers = ["classProperty", "classMethod", "typeProperty", "typeMethod", "parameterProperty", "accessor"];
const objectLiteralMembers = ["objectLiteralProperty", "objectLiteralMethod"];
// eslint-disable-next-line unicorn/no-null -- undefined doesn't work to clear the format
const NO_FORMAT = null;

const createTrailingUnderscoreConfig = requireOrForbid => [
  "error",
  {
    selector: classAndTypeMembers,
    format: NO_FORMAT,
    trailingUnderscore: requireOrForbid,
  },
  // Exception: Ignore quoted properties for mangling requirements
  {
    selector: classAndTypeMembers,
    modifiers: ["requiresQuotes"],
    format: NO_FORMAT,
  },
];

const requireMangleUnderscoreConfig = createTrailingUnderscoreConfig("require");
const forbidApiUnderscoreConfig = createTrailingUnderscoreConfig("forbid");

const namingConventionsConfig = [
  "warn",
  // Default
  {
    selector: "default",
    format: ["strictCamelCase"],
    leadingUnderscore: "forbid",
    trailingUnderscore: "forbid",
  },
  // Imports
  {
    selector: "import",
    format: ["strictCamelCase", "PascalCase", "UPPER_CASE"],
  },
  // Types and enums
  {
    selector: "typeLike",
    format: ["PascalCase"],
  },
  {
    selector: "enumMember",
    format: ["UPPER_CASE"],
  },
  // Class & Object Members
  {
    selector: [...classAndTypeMembers, ...objectLiteralMembers],
    format: ["strictCamelCase"],
    trailingUnderscore: "allow",
  },
  {
    selector: "classProperty",
    modifiers: ["static", "readonly"],
    format: ["UPPER_CASE"],
    trailingUnderscore: "allow",
  },
  // Variables & Parameters
  {
    selector: ["variable", "parameter"],
    format: ["strictCamelCase"],
    leadingUnderscore: "allow",
  },
  {
    selector: "variable",
    modifiers: ["const", "global"],
    format: ["strictCamelCase", "UPPER_CASE"],
    leadingUnderscore: "allow",
  },
  {
    selector: "variable",
    modifiers: ["const", "global"],
    types: ["string", "number", "boolean"],
    format: ["UPPER_CASE"],
    leadingUnderscore: "allow",
  },
  // Exceptions
  {
    selector: [...classAndTypeMembers, ...objectLiteralMembers, "enumMember"],
    modifiers: ["requiresQuotes"],
    format: NO_FORMAT,
  },
];

export default defineConfig(
  // Ignore patterns
  { ignores: ["**/.venv", "**/__pycache__", "**/dist", "**/node_modules", "**/target"] },

  // Base configs
  eslintJs.configs.recommended,
  eslintPluginUnicorn.configs.recommended,

  // General (JavaScript and TypeScript)
  {
    files: ["**/*.{js,mjs,cjs,ts,mts,cts}"],
    languageOptions: {
      sourceType: "module",
      ecmaVersion: "latest",
      globals: { ...globals.browser },
      parser: tseslint.parser,
      parserOptions: {
        projectService: {
          allowDefaultProject: ["eslint.config.js", "fractal-explorer-ui/vite.config.ts"],
          defaultProject: "tsconfig.base.json",
        },
        tsconfigRootDir: import.meta.dirname,
      },
    },
    plugins: {
      "simple-import-sort": simpleImportSort,
      // Alias to separate mangling naming conventions from general naming conventions to allow different severities.
      mangling: tseslint.plugin,
      // Required to resolve @typescript-eslint rules for JS files, since the preset configs are restricted to TS files.
      "@typescript-eslint": tseslint.plugin,
    },
    rules: {
      "simple-import-sort/imports": "warn",
      "simple-import-sort/exports": "warn",
      "no-unused-vars": "off",
      "@typescript-eslint/no-unused-vars": unusedVariablesConfig,
      "@typescript-eslint/naming-convention": namingConventionsConfig,
      "mangling/naming-convention": requireMangleUnderscoreConfig,
      "unicorn/prevent-abbreviations": "off",
    },
  },

  // TypeScript
  {
    files: ["**/*.{ts,mts,cts}"],
    extends: [...tseslint.configs.strictTypeChecked, ...tseslint.configs.stylisticTypeChecked],
  },

  // API definitions (prevent mangling)
  {
    files: ["**/*api.ts"],
    rules: {
      "mangling/naming-convention": forbidApiUnderscoreConfig,
    },
  },

  // Config files
  {
    files: ["**/*.config.{js,mjs,cjs,ts,mts,cts}"],
    languageOptions: {
      globals: { ...globals.node },
    },
    rules: {
      "mangling/naming-convention": "off",
    },
  },

  // Prettier
  eslintConfigPrettier,
);
