import eslintJs from "@eslint/js"
import { defineConfig } from "eslint/config"
import eslintConfigPrettier from "eslint-config-prettier"
import simpleImportSort from "eslint-plugin-simple-import-sort"
import eslintPluginUnicorn from "eslint-plugin-unicorn"
import globals from "globals"
import tseslint from "typescript-eslint"

// Allow unused variables starting with "_". This matches the behavior of the TypeScript compiler (tsc).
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
    },
  },

  // Config files
  {
    files: ["**/*.config.{js,mjs,cjs,ts,mts,cts}"],
    languageOptions: {
      globals: globals.node,
    },
  },

  // Prettier
  eslintConfigPrettier,
])
