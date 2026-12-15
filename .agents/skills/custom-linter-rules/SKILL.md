---
name: custom-linter-rules
description: >-
  Use when adding, modifying, or testing custom oxlint AST rules (project/*) or custom
  html-validate rules (strict-html/*) under tools/linters/.
---

# Custom Linter Rules

Custom project rules live in `tools/linters/` as zero-build strict TypeScript
(`tools/linters/tsconfig.json`, `NodeNext` module resolution, `declaration: true`,
`isolatedDeclarations: true`, `noEmit: true`, `erasableSyntaxOnly: true`) and execute directly as
`.ts` files on Node `>=26` (`26 LTS`).

- Always include `.ts` extensions on relative imports, use `snake_case` file stems (`*_test.ts`,
  `test_support.ts`, `plugin.ts`), and stick strictly to erasable TypeScript syntax under all 12
  type-aware `typescript/no-unsafe-*` rules.
- `.oxlintrc.json` (whose `"rules"` maps stay alphabetically sorted via `repo_lint` `config-sorted`)
  enables `project/identifier-case`, `project/class-encapsulation` (enforcing 4-band
  `public readonly -> #private readonly -> public mutable -> #private mutable` fields above
  `constructor()` and constructor-first method ordering), and `project/declaration-spacing`
  repo-wide (enabling `allowEstreeVisitors: true` strictly for `tools/linters/oxlint/**/*.ts` so
  ESTree AST-visitor map keys returned from `create(...)` are exempted only in custom oxlint rules,
  and `allowObjectPropertyKeys: true` for `**/*.config.*` third-party tool configs;
  `tools/repo_lint` enforces the repo-wide `.js`/`.mjs`/`.cjs`/`.jsx`/`.tsx` extension ban via
  `repo_lint.toml`) while scoping UI-specific AST rules (`project/no-inline-style-attribute`,
  `project/no-side-effect-assert`, `project/pure-api-contract`, `project/safe-url-sink`) to the
  frontend UI workspace directory (`"contract"` mode on `**/*_api.ts`, `"consumer"` mode on other UI
  modules). Frontend `src/worker/**/*.ts` files use built-in `eslint/no-restricted-globals` to ban
  `document` and `window`.

## Adding or Updating an `oxlint` Rule (`project/<rule-name>`)

1. **Rule module (`tools/linters/oxlint/<rule_stem>.ts`):**
   - Export a typed `OxlintRule` using closed discriminated-union ESTree node variants (`AstNode`,
     `RuleContext`, etc.) from `./ast_types.ts` and shared AST/casing predicates (`getMemberKey`,
     `collectPatternIdentifiers`, `isPrimitiveLiteralInitializer`, `unwrapChain`) from
     `./ast_queries.ts` (never open `[key: string]: unknown` index signatures).
   - Keep exported declarations above private helpers (`ts-public-first`) in top-down caller-before-
     callee order (`ts-call-stepdown`), staying within `.oxlintrc.json` function length (`<= 65`
     lines) and modified cyclomatic complexity (`<= 10`) caps while keeping mutable per-file state
     inside `create(context)`.
   - **AST invariants:**
     - `oxlint` attaches circular `parent` pointers to AST nodes; any recursive subtree walk
       **must** skip `key === "parent" || key === "loc" || key === "range"`.
     - Handle `PrivateIdentifier` (`#field`), `ChainExpression` (`fn?.()`), namespace calls
       (`ns.assert()`), inline `ImportSpecifier.importKind === "type"`, and deep-`readonly`
       `TSPropertySignature` / `TSIndexSignature` / `TSArrayType` / `TSTupleType` nodes where
       relevant.
2. **Plugin registration & `.oxlintrc.json` overrides:**
   - Register `"<rule-name>"` in `tools/linters/oxlint/plugin.ts` (and assert registration in
     `tools/linters/oxlint/plugin_test.ts`).
   - **Override invariant:** Every entry in `.oxlintrc.json` `"overrides"` that configures any
     `"project/*"` rule **must** also include `"jsPlugins": ["./tools/linters/oxlint/plugin.ts"]`
     (`oxlint` requires plugin registration in each override block referencing the plugin's
     namespace).
   - If the rule targets new file extensions, keep `.github/ci.toml` (`check-lint-ts`,
     `check-tests-linters`) aligned and regenerate `.github/workflows/ci.yaml` via `just fix`.
3. **Unit tests (`tools/linters/oxlint/<rule_stem>_test.ts`):**
   - Test both `valid` and `invalid` cases (including rule options and Windows/POSIX file-path
     boundaries) using `testOxlintRule` from `./test_support.ts` (`RuleTester` from
     `oxlint/plugins-dev`).

## Adding or Updating an `html-validate` Rule (`strict-html/<rule-name>`)

1. **Rule class (`tools/linters/html-validate/<rule_stem>.ts`):**
   - Extend `Rule` from `html-validate` with `public override documentation(): RuleDocumentation`
     and `public override setup(): void` subscribing to DOM/tag events. Use deterministic ASCII
     comparisons (`<` / `>`) rather than locale-dependent `localeCompare`.
2. **Plugin registration & config:**
   - Register `"strict-html/<rule-name>"` (full prefixed rule ID required) in
     `tools/linters/html-validate/plugin.ts` (tested in `plugin_test.ts`) and enable it in
     `.htmlvalidate.json`.
3. **Unit tests (`tools/linters/html-validate/<rule_stem>_test.ts`):**
   - Write `node:test` suites (`void describe(...)`, `void it(...)`) using `createRuleValidator`,
     `expectValidHtml`, and `expectInvalidHtml` from `./test_support.ts`.

## Verification

1. Fast iteration: `just check-tests-linters`, `just check-types-ts`, `just check-lint-ts`, and
   `just check-lint-html`.
2. Final gate: `just fix` followed by `just check`. Whenever custom `oxlint` rule plugins and
   `.oxlintrc.json` change together, remind the user to run `Oxc: Restart Language Server` in the
   editor so cached `jsPlugins` workers reload cleanly.
