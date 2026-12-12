---
name: custom-linter-rules
description: >-
  Use when adding, modifying, or testing custom oxlint AST rules (project/*) or custom
  html-validate rules (strict-html/*) under tools/linters/.
---

# Custom Linter Rules

Custom project rules live in `tools/linters/` as zero-build strict TypeScript
(`tools/linters/tsconfig.json`, `NodeNext` module resolution, `noEmit: true`,
`erasableSyntaxOnly: true`) and execute directly as `.ts` files on Node `>=26` (`26 LTS`).

- Always include `.ts` extensions on relative imports and stick strictly to erasable TypeScript
  syntax (no `enum`, `namespace`, or constructor parameter properties).
- `.oxlintrc.json` enables `project/identifier-case` repo-wide (enabling `allowEstreeVisitors: true`
  strictly for `tools/linters/oxlint/**/*.ts` so ESTree AST-visitor map keys inside `create(...)`
  are exempted only in custom oxlint rules, and `allowObjectPropertyKeys: true` for `**/*.config.*`
  third-party tool configs; `tools/repo_lint` enforces the repo-wide
  `.js`/`.mjs`/`.cjs`/`.jsx`/`.tsx` extension ban via `repo_lint.toml`) while scoping UI-specific
  AST rules (`project/mangling-underscore`, `project/no-inline-style-attribute`,
  `project/no-side-effect-assert`) to `fractal-explorer-ui/**/*` (and `**/*.config.*` where
  applicable) so `tools/linters/` never self-hosts UI mangling rules.
  `fractal-explorer-ui/src/worker/**/*.ts` uses built-in `eslint/no-restricted-globals` to ban
  `document` and `window`.

## Adding or Updating an `oxlint` Rule (`project/<rule-name>`)

1. **Rule module (`tools/linters/oxlint/<rule-name>.rule.ts`):**
   - Export a typed `OxlintRule` using `AstNode` / `RuleContext` from `./ast.types.ts` (and
     `getMemberKey` / `collectPatternIdentifiers` from `./ast.utils.ts`).
   - Hoist pure helper functions to module scope so `create(context)` stays well within
     `.oxlintrc.json` function length (`<= 65` lines) and modified cyclomatic complexity (`<= 10`)
     caps while keeping mutable per-file state inside `create(context)`.
   - **AST invariants:**
     - `oxlint` attaches circular `parent` pointers to AST nodes; any recursive subtree walk
       **must** skip `key === "parent" || key === "loc" || key === "range"`.
     - Handle `PrivateIdentifier` (`#field`), `ChainExpression` (`fn?.()`), namespace calls
       (`ns.assert()`), and `TSTypeLiteral` / `TSInterfaceBody` (`readonly` + zero value statements
       in `api.ts`) where relevant.
2. **Plugin registration & `.oxlintrc.json` overrides:**
   - Register `"<rule-name>"` in `tools/linters/oxlint/index.ts`.
   - **Override invariant:** Every entry in `.oxlintrc.json` `"overrides"` that configures any
     `"project/*"` rule **must** also include `"jsPlugins": ["./tools/linters/oxlint/index.ts"]`
     (`oxlint` requires plugin registration in each override block referencing the plugin's
     namespace).
   - If the rule targets new file extensions, keep `.github/ci.toml` (`check-lint-ts`,
     `check-tests-linters` `paths`) aligned and regenerate `.github/workflows/ci.yaml` via
     `just fix`.
3. **Unit tests (`tools/linters/oxlint/<rule-name>.rule.test.ts`):**
   - Test both `valid` and `invalid` cases (including rule options and Windows/POSIX file-path
     boundaries) using `testOxlintRule` from `./test.utils.ts` (`RuleTester` from
     `oxlint/plugins-dev`).

## Adding or Updating an `html-validate` Rule (`strict-html/<rule-name>`)

1. **Rule class (`tools/linters/html-validate/<rule-name>.rule.ts`):**
   - Extend `Rule` from `html-validate` with `public override documentation(): RuleDocumentation`
     and `public override setup(): void` subscribing to DOM/tag events. Use deterministic ASCII
     comparisons (`<` / `>`) rather than locale-dependent `localeCompare`.
2. **Plugin registration & config:**
   - Register `"strict-html/<rule-name>"` (full prefixed rule ID required) in
     `tools/linters/html-validate/index.ts` and enable it in `.htmlvalidate.json`.
3. **Unit tests (`tools/linters/html-validate/<rule-name>.rule.test.ts`):**
   - Write `node:test` suites (`void describe(...)`, `void it(...)`) using `createRuleValidator`,
     `expectValidHtml`, and `expectInvalidHtml` from `./test.utils.ts`.

## Verification

1. Fast iteration: `just check-tests-linters`, `just check-types-ts`, `just check-lint-ts`, and
   `just check-lint-html`.
2. Final gate: `just fix` followed by `just check`. Whenever custom `oxlint` `.rule.ts` plugins and
   `.oxlintrc.json` change together, remind the user to run `Oxc: Restart Language Server` in the
   editor so cached `jsPlugins` workers reload cleanly.
