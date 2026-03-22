import eslintJs from "@eslint/js"
import { defineConfig } from "eslint/config"
import eslintConfigPrettier from "eslint-config-prettier"
import simpleImportSort from "eslint-plugin-simple-import-sort"
import eslintPluginUnicorn from "eslint-plugin-unicorn"
import globals from "globals"
import tseslint from "typescript-eslint"

// Unused variables are allowed when prefixed with an underscore. This matches the behavior of the TypeScript compiler (tsc).
const unusedIgnorePattern = "^_"
const unusedVariablesConfig = [
  "warn",
  {
    args: "all",
    argsIgnorePattern: unusedIgnorePattern,
    caughtErrors: "all",
    caughtErrorsIgnorePattern: unusedIgnorePattern,
    destructuredArrayIgnorePattern: unusedIgnorePattern,
    varsIgnorePattern: unusedIgnorePattern,
    ignoreRestSiblings: true,
    reportUsedIgnorePattern: true,
  },
]

// Naming conventions are optimized for property mangling. A trailing underscore is required generally, but is prohibited for API definitions.
const classAndTypeMembers = ["classProperty", "classMethod", "typeProperty", "typeMethod", "accessor", "parameterProperty"]
const requireMangleUnderscoreConfig = [
  "error",
  {
    selector: classAndTypeMembers,
    // eslint-disable-next-line unicorn/no-null -- undefined doesn't work here
    format: null,
    trailingUnderscore: "require",
  },
]
const forbidApiUnderscoreConfig = [
  "error",
  {
    selector: classAndTypeMembers,
    format: ["camelCase"],
    trailingUnderscore: "forbid",
  },
]
const namingConventionsConfig = [
  "warn",
  {
    selector: classAndTypeMembers,
    format: ["camelCase"],
    trailingUnderscore: "allow",
  },
  {
    selector: "typeLike",
    format: ["PascalCase"],
  },
  {
    selector: "parameter",
    format: ["camelCase"],
    leadingUnderscore: "allow",
  },
]

export default defineConfig([
  // Ignore patterns
  { ignores: ["**/__pycache__", "**/.venv", "**/dist", "**/node_modules", "**/target"] },

  // Base configs
  eslintJs.configs.recommended,
  eslintPluginUnicorn.configs.recommended,

  // General (JavaScript and TypeScript)
  {
    files: ["**/*.{js,mjs,cjs,ts,mts,cts}"],
    languageOptions: {
      sourceType: "module",
      ecmaVersion: "latest",
      globals: globals.browser,
    },
    plugins: {
      "simple-import-sort": simpleImportSort,
      // Alias to allow configuring the same rule multiple times with different severities
      "@typescript-eslint-alias": tseslint.plugin,
    },
    rules: {
      "simple-import-sort/imports": "warn",
      "simple-import-sort/exports": "warn",
      "no-unused-vars": unusedVariablesConfig,
    },
  },

  // TypeScript
  {
    files: ["**/*.{ts,mts,cts}"],
    extends: [...tseslint.configs.strictTypeChecked, ...tseslint.configs.stylisticTypeChecked],
    languageOptions: {
      parser: tseslint.parser,
      parserOptions: {
        projectService: {
          allowDefaultProject: ["fractal-explorer-ui/vite.config.ts"],
          defaultProject: "tsconfig.base.json",
        },
        tsconfigRootDir: import.meta.dirname,
      },
    },
    rules: {
      "no-unused-vars": "off",
      "@typescript-eslint/no-unused-vars": unusedVariablesConfig,
      "@typescript-eslint/naming-convention": requireMangleUnderscoreConfig,
      "@typescript-eslint-alias/naming-convention": namingConventionsConfig,
    },
  },

  // API definitions (prevent mangling)
  {
    files: ["**/api.ts"],
    rules: {
      "@typescript-eslint/naming-convention": forbidApiUnderscoreConfig,
    },
  },

  // Config files
  {
    files: ["**/*.config.{js,mjs,cjs,ts,mts,cts}"],
    languageOptions: {
      globals: globals.node,
    },
    rules: {
      "@typescript-eslint/naming-convention": "off",
      "@typescript-eslint-alias/naming-convention": "off",
    },
  },

  // Prettier
  eslintConfigPrettier,
])
