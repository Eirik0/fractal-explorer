---
name: s0-verifiers-and-lsp
description: >-
  Use when adding, modifying, or testing Stratum S0 static analyzers, CSS/HTML/TypeScript/Rust AST
  rules, repo_lint_core RepoVfs/check_file/ByteSpan/TextEdit invariants, repo_lint_lsp, or
  tools/py_repo_lint/.
---

# Stratum `S0` Verifiers & Language Server (`repo_lint_core` / `repo_lint_lsp`)

Repository-wide static verification lives natively in the isolated 3-crate `tools/repo_lint/` Rust
workspace (`#![forbid(unsafe_code)]`, own `Cargo.lock` and `deny.toml`) plus `tools/py_repo_lint/`
for Python AST outline checks:

- **`repo_lint_core` (`tools/repo_lint/crates/repo_lint_core/`):** Pure, zero-Git,
  zero-symbol-parser verification kernel operating strictly over `Arc<[u8]>` `RepoVfs` snapshots
  (`check_vfs`, `check_vfs_raw`, `check_vfs_domains` over `CheckDomain`, and `check_file`),
  returning `Diagnostic` records with optional UTF-8 `ByteSpan` highlights and non-overlapping
  `TextEdit` records.
- **`repo_lint_lsp` (`tools/repo_lint/crates/repo_lint_lsp/`):** Editor-facing `WorkspaceSession`
  combining `RepoVfs::with_overlay(...)` and `repo_lint_core::check_file(...)` with exact UTF-8 <->
  UTF-16 LSP range translation.
- **`repo_lint` (`tools/repo_lint/crates/repo_lint/`):** Single `[[bin]]` host exposing `check`
  (`--domain=<all|topology|proofs|rust|ts|css|html>[,...]`, `--format=human|agent-jsonl|github` with
  automatic `github` annotation output under `GITHUB_ACTIONS=true`), `check-thresholds`,
  `check-symbols`, `emit-contracts`, `metrics`, and `digest`.

## Core `check_vfs_raw` + `check_file` + `ByteSpan` / `TextEdit` Invariants

1. **Dual-entrypoint parity:** Every new analyzer in `repo_lint_core` must wire into **both**
   `check_vfs_raw` (whole-repository CLI/CI runs) and `check_file` (single-file overlay checks used
   by `repo_lint_lsp`), producing identical diagnostics and spans for the target file without
   leaking diagnostics from unrelated neighbor files.
2. **Exact `ByteSpan` & non-overlapping `TextEdit` discipline:** Populate `Diagnostic::span` with
   exact half-open UTF-8 `ByteSpan` ranges (`start <= end`, valid UTF-8 boundaries) so LSP squiggles
   highlight the offending token rather than defaulting to column `0`. Any deterministic fix
   attached via `Diagnostic::edits` must pass `apply_text_edits` (valid UTF-8 boundaries, strictly
   non-overlapping).
3. **Single-parse per-language architecture (`rules/` + `lang/`):**
   - **Shared rule engines (`rules/`):** Language-agnostic primitives with zero downward dependency
     on `lang/` or `topology/`: `comments` (comment scanning, banners/`TODO`, `is_test_like_path`),
     `ordering` (`ByteSpan`-aware monotonic visibility/constructor band checker), `stepdown`
     (`Ord`-tiered Tarjan Call-DAG Stepdown), `proofs`/`proof_symbols` (`proof-ref:` &
     `**Symbols:**` parity), and `rust_cfg` (`#[cfg(test)]` predicates).
   - **Uniform language analyzers (`lang/`):** `lang.rs` dispatches each file once to its language
     analyzer (`css`, `html`, `markdown`, `python`, `rust`, `ts`), parsing `.rs`, `.ts`, `.css`, and
     `.html` at most once per `check_vfs_raw` or `check_file` call. Adding a rule to any language
     follows one pattern: create `lang/<lang>/<rule>.rs` + `<rule>_test.rs` and invoke it from
     `lang/<lang>.rs`.
   - **CSS (`lang/css*`):** Pure-Rust CSS tokenizer and recursive block parser enforcing
     `css-syntax-error`, `css-no-important`, `css-duplicate-property`, `css-duplicate-selector`
     (container-scoped), `css-unknown-property`, `css-property-order` (canonical Recess order),
     `css-value-hygiene` (modern `rgb()`/`hsl()`, lowercase/short hex, unitless `0` lengths), and
     local + cross-file `css-var-parity` (`var(--*)`).
   - **Strict HTML (`lang/html*`):** Pure-Rust HTML5 tokenizer and element-tree parser enforcing
     `html-doctype` (exact lowercase `<!doctype html>` + `<html lang>`/`<head>`/`<title>`/`<body>`),
     `html-tag-balance`, `html-duplicate-attr`, `html-attr-quotes`, `html-attr-sorted` (12-item
     priority prefix followed by deterministic ASCII `<` order), `html-duplicate-id`,
     `html-kebab-case`, `html-no-inline-script`, `html-no-inline-style`, `html-require-main`,
     `html-a11y` (explicit `<button type>` + labeled `<input>`/`<select>`/`<textarea>`),
     `html-require-sri`, and `html-tab-target-parity` (`data-tab-target="#id"`).
   - **Rust & TypeScript (`lang/rust*`, `lang/ts*`):** Single `syn::parse_file` per `.rs` file
     (`outline`, `spacing`, `attrs`, `docs`, `hygiene`) and single `oxc_parser::Parser` per `.ts`
     file (`outline`, `declaration_spacing`, `hygiene`, `class_encapsulation`, `identifier_case`,
     `dom_and_url`, `no_side_effect_assert`, `pure_api_contract`), sharing `rules::ordering` and
     `rules::stepdown` with symmetric production-only outline scopes.
4. **Portability & directory-stem hygiene:** Keep `tools/repo_lint/**` and `repo_lint.toml` `100%`
   project-agnostic (`project-portability`), keep directories under `<= 12` logical stems (grouping
   analyzers into cohesive submodule folders rather than flat root files), keep every hand-authored
   file `<= 800` lines / `<= 46,080` bytes, and mount co-located `<stem>_test.rs` siblings testing
   both positive and negative cases (negative specimens strictly inside inline string literals or
   `.txtar` fixtures).

## Verification

1. Fast iteration: `just check-s0` plus `just check-architecture` / `just check-lint` (or
   `just check-fast`) and `just metrics`.
2. Final gate: `just fix`, `just check`, and `just check-thresholds`.
