---
name: custom-linter-rules
description: >-
  Use when adding, modifying, or testing custom oxlint AST rules (project/*) or custom html-validate rules (strict-html/*)
  under tools/linters/.
---

# Custom Linter Rules

Custom project rules live in `tools/linters/` as zero-build strict TypeScript (`tools/linters/tsconfig.json`, `NodeNext` module
resolution, `noEmit: true`, `erasableSyntaxOnly: true`) and execute directly as `.ts` files on Node `>=22.18` / `26 LTS`.

- Always include `.ts` extensions on relative imports and stick strictly to erasable TypeScript syntax (no `enum`, `namespace`,
  or constructor parameter properties).
- `.oxlintrc.json` enables `project/no-js-files` and `project/no-ts-enum` repo-wide while scoping UI-specific AST rules
  (`project/identifier-case`, `project/mangling-underscore`, `project/no-side-effect-assert`) to `fractal-explorer-ui/**/*` and
  `**/*.config.*` so `tools/linters/` never self-hosts UI mangling rules.

## Adding or Updating an `oxlint` Rule (`project/<rule-name>`)

1. **Rule module (`tools/linters/oxlint/<rule-name>.rule.ts`):**
   - Export a typed `OxlintRule` using `AstNode` / `RuleContext` from `./ast.types.ts` (and helpers from `./ast.utils.ts`).
   - Keep per-file state scoped inside `create(context)` so each file visit starts clean.
   - **AST recursion invariant:** `oxlint` attaches circular `parent` pointers to AST nodes; any recursive subtree walk
     **must** skip `key === "parent" || key === "loc" || key === "range"`. Remember to handle `PrivateIdentifier` (`#field`),
     `ChainExpression` (`fn?.()`), and `TSTypeLiteral` where relevant.
2. **Plugin registration & `.oxlintrc.json` overrides:**
   - Register `"<rule-name>"` in `tools/linters/oxlint/index.ts`.
   - **Override invariant:** Every entry in `.oxlintrc.json` `"overrides"` that configures any `"project/*"` rule **must** also
     include `"jsPlugins": ["./tools/linters/oxlint/index.ts"]` (`oxlint` requires plugin registration in each override block
     referencing the plugin's namespace).
   - If the rule targets new file extensions, keep `.github/workflows/ci.yaml` `determine-which-jobs` (`check-lint-ts`)
     `pathspec`s aligned.
3. **Unit tests (`tools/linters/oxlint/<rule-name>.rule.test.ts`):**
   - Test both `valid` and `invalid` cases (including rule options and file-path boundaries) using `testOxlintRule` from
     `./test.utils.ts` (`RuleTester` from `oxlint/plugins-dev`).

## Adding or Updating an `html-validate` Rule (`strict-html/<rule-name>`)

1. **Rule class (`tools/linters/html-validate/<rule-name>.rule.ts`):**
   - Extend `Rule` from `html-validate` with `public override documentation(): RuleDocumentation` and
     `public override setup(): void` subscribing to DOM/tag events. Use deterministic ASCII comparisons (`<` / `>`) rather than
     locale-dependent `localeCompare`.
2. **Plugin registration & config:**
   - Register `"strict-html/<rule-name>"` (full prefixed rule ID required) in `tools/linters/html-validate/index.ts` and enable
     it in `.htmlvalidate.json`.
3. **Unit tests (`tools/linters/html-validate/<rule-name>.rule.test.ts`):**
   - Write `node:test` suites (`void describe(...)`, `void it(...)`) using `createRuleValidator`, `expectValidHtml`, and
     `expectInvalidHtml` from `./test.utils.ts`.

## Verification

1. Fast iteration: `make check-test-linters`, `make check-types-ts`, `make check-lint-ts`, and `make check-lint-html`.
2. Final gate: `make fix` followed by `make check`.
