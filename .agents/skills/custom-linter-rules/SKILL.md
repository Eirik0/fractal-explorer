---
name: custom-linter-rules
description: >-
  Use when adding, modifying, or testing custom oxlint AST rules (project/*) or custom html-validate rules (strict-html/*)
  under tools/linters/.
---

# Custom Linter Rules

Custom project rules live in `tools/linters/` as strict TypeScript (`tools/linters/tsconfig.json`, `NodeNext` module resolution
with `rewriteRelativeImportExtensions: true`) and compile via `tsc -b` to gitignored `tools/linters/dist/`.

- Always include `.ts` extensions on relative imports inside `tools/linters/**/*.ts`.
- `.oxlintrc.json` disables `project/mangling-underscore` and enables `allowObjectLiteralPascalCase` for AST visitor keys under
  `tools/linters/**/*.ts`.
- `Makefile` rebuilds `tools/linters/dist/.make.linters-built` automatically before lint, typecheck, and linter test targets.

## Adding or Updating an `oxlint` Rule (`project/<rule-name>`)

1. **Rule module (`tools/linters/oxlint/<rule-name>.rule.ts`):**
   - Export a typed `OxlintRule` using `AstNode` / `RuleContext` from `./ast.types.ts` (and helpers from `./ast.utils.ts`).
     Keep any per-file state scoped inside `create(context)` so each file visit starts clean.
2. **Plugin registration & config:**
   - Register `"<rule-name>"` in `tools/linters/oxlint/index.ts`.
   - Enable `"project/<rule-name>": "error"` (and any path-scoped `overrides`) in `.oxlintrc.json`.
3. **Unit tests (`tools/linters/oxlint/<rule-name>.rule.test.ts`):**
   - Test both `valid` and `invalid` cases (including rule options and file-path boundaries) using `testOxlintRule` from
     `./test.utils.ts` (`RuleTester` from `oxlint/plugins-dev`).

## Adding or Updating an `html-validate` Rule (`strict-html/<rule-name>`)

1. **Rule class (`tools/linters/html-validate/<rule-name>.rule.ts`):**
   - Extend `Rule` from `html-validate` with `public override documentation(): RuleDocumentation` and
     `public override setup(): void` subscribing to DOM/tag events.
2. **Plugin registration & config:**
   - Register `"strict-html/<rule-name>"` (full prefixed rule ID required) in `tools/linters/html-validate/index.ts`.
   - Enable `"strict-html/<rule-name>": "error"` in `.htmlvalidate.json`.
3. **Unit tests (`tools/linters/html-validate/<rule-name>.rule.test.ts`):**
   - Write `node:test` suites (`void describe(...)`, `void it(...)`) using `createRuleValidator`, `expectValidHtml`, and
     `expectInvalidHtml` from `./test.utils.ts`.

## Verification

1. Fast iteration: `make check-test-linters`, `make check-lint-ts`, and `make check-lint-html`.
2. Final gate: `make fix` followed by `make check`.
