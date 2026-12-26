---
name: s0-verifiers-and-lsp
description: >-
  Use when adding, modifying, or testing Stratum S0 static analyzers,
  CSS/HTML/TypeScript/Python/Rust AST rules, tarski_core RepoVfs/check_file/ByteSpan/TextEdit
  invariants, tarski_lsp, or tools/vscode-tarski/.
---

# Stratum `S0` Verifiers & Language Server (`tarski_core` / `tarski_lsp`)

Repository-wide static verification lives natively in the isolated 3-crate `tools/tarski/` Rust
workspace (`#![forbid(unsafe_code)]`, own `Cargo.lock`, `deny.toml`, and
`tools/tarski/.cargo/{config,mutants}.toml`, with `[profile.dev.package."*"] opt-level = 2` in
`tools/tarski/Cargo.toml` so dev AST parser dependencies run optimized):

- **`tarski_core` (`tools/tarski/crates/tarski_core/`):** Pure, zero-Git, zero-symbol-parser
  verification kernel operating strictly over `Arc<[u8]>` `RepoVfs` snapshots keyed by non-empty,
  repo-contained `RepoPath(Arc<str>)` paths (`RepoPath::try_new` + `#[serde(try_from = "String")]`
  reject empty paths and `..` escapes, assert-backed `RepoPath::new` serves statically valid
  literals, POSIX `file_name`/`file_stem`/`extension`/`has_extension` accessors eliminate
  `Path::new` across analyzers, zero `Deref`/blanket `From<&str>`/`PartialEq<str>`, `is_file`/
  `read_bytes`/`read_utf8` and single-file entrypoints `check_file`, `fix_file_in_vfs`,
  `resolve_proof_links_in_file`, and `select_non_overlapping_edits` take `&RepoPath` directly, and
  `find_file(&str) -> Option<&RepoPath>` resolves raw repo-relative probes without allocating, and
  `[general].use_gitignore` (default `true`, parsed solely in `config.rs` via `peek_ignore_policy`
  and injected as `IgnorePolicy` into `vfs.rs` disk walkers and standalone `IgnoreMatcher::from_vfs`
  rather than stored on `RepoVfs`) drives a zero-dependency ASCII `fnmatch` `.gitignore` matcher in
  `vfs/gitignore.rs` wrapped by `vfs::IgnoreMatcher` (`matches_rule` + snapshot-scoped
  `is_ignored_in` enforcing Git tracked-file precedence while always pruning `.git` and
  `IGNORED_WALK_DIRS` via `is_ignored_walk_path`), `TarskiError`, `config/naming.rs` (single-tier
  `[naming]` with `allowed_compounds`, `allowed_directories`, and monotonic additive
  `[[naming.scoped]]` validated against `string | string[]` replacement hints), `config/waivers.rs`
  (`waivers_path` / `stale-waiver` / `WaiverMap`),
  `TarskiConfig::{is_policy_manifest, is_policy_or_waiver_manifest}`, semantic `WatchedInputs`
  (`watched_inputs`, including `**/.gitignore` when `use_gitignore = true`), and sole public
  verification entrypoints (`check_vfs`, `check_vfs_raw`, `check_vfs_domains`, `check_file`,
  `fix_vfs_domains`, `fix_file_in_vfs`) returning `Diagnostic` records with optional UTF-8
  `ByteSpan` highlights and non-overlapping `TextEdit` records (keeping `check_file` and
  `check_vfs_raw` in 100% parity over files present in `RepoVfs` while skipping absent paths).
- **`tarski_lsp` (`tools/tarski/crates/tarski_lsp/`):** Zero-dependency JSON-RPC 2.0
  `Content-Length` `stdio` Language Server (`LspServer`, `transport`, `uri`, `WorkspaceSession`,
  `OpenDocumentState`, and `DocumentSnapshot`) combining `RepoVfs::with_overlay(...)`,
  `IgnoreMatcher` derived from `base_vfs`'s `tarski.toml`, exact UTF-8 <-> UTF-16 range translation,
  `publishDiagnostics` (scoping open-document diagnostics strictly to `open_documents`,
  short-circuiting `IGNORED_WALK_DIRS` and untracked `.gitignore` paths via
  `WorkspaceSession::is_ignored_path` while keeping dynamically `.gitignore`-ignored tabs synced
  through incremental `didChange`/`didSave` edits, honoring Git tracked-file precedence for files
  already tracked in `base_vfs`, skipping full disk reloads on `workspace/didChangeWatchedFiles`
  when `WorkspaceSession::should_reload_on_watched_path` is `false` for every `FileEvent`,
  evaluating Rust, TypeScript, Python, CSS, HTML, TOML, JSON/JSONC, Markdown, and dictionaries
  synchronously on `didOpen`/`didChange`/`didSave` with zero `.venv` or subprocess dependency,
  patching tracked files `O(1)` in memory on `didSave` while reloading `WorkspaceSession` via
  `apply_reloaded_vfs_after_save` on active `.gitignore` or `use_gitignore` policy saves and
  refreshing peer open buffers, and advertising `tarski_core::watched_inputs`-derived
  `experimental.watchGlobs` + `experimental.ignoredDirs` at `initialize`), `quickfix` +
  `source.fixAll.tarski` CodeActions, and clickable `<id>#<slug>` `proof-ref:` `DocumentLink`s.
- **`tarski` (`tools/tarski/crates/tarski/`):** Single `[[bin]]` host exposing `check`
  (`--domain=<all|topology|proofs|rust|ts|python|css|html>[,...]`,
  `--format=human|agent-jsonl|github` with automatic `github` annotation output under
  `GITHUB_ACTIONS=true`), `fix` (`--domain=<list>`, `--dry-run`, atomic CRLF/LF-preserving writes
  wired into `just fix`), `lsp` (`--root <dir>`), `check-thresholds`, `check-symbols`,
  `emit-contracts` (emitting Rust `#[serde]` DTOs, `pub const` literals, and optional
  `manifest_constants` scalar dotted keys validated by `manifest_freshness`), `metrics`, and
  `digest`.
- **`tools/vscode-tarski/` & `tools/tasks/package_vsix.py`:** Zero-dependency VS Code client
  (`vscode.d.ts` + `editor_host.ts` `EditorHost` seam, `tarski.enable` / `serverPath` / `trace`,
  filtering `experimental.ignoredDirs` across file watchers and open/change/save/close/CodeAction/
  DocumentLink requests so `.venv`/`node_modules`/`target` buffers never cross JSON-RPC, and
  forwarding debounced bounded LSP `FileEvent[]` URIs capped at 64 with `{ changes: [] }` overflow
  fallback for server-side `.gitignore` filtering) spawning an isolated shadow copy of the prebuilt
  `tarski` binary (preventing Windows `LNK1104` locks during `S0` rebuilds, hot-reloading on binary
  updates, and standing by quietly when unbuilt without invoking `cargo`), packaged and installed
  locally via `just package-vsix` / `just install-vsix` and verified across 3 OSes via
  `just check-tests-vsix`.

## Core `check_vfs_raw` + `check_file` + `ByteSpan` / `TextEdit` Invariants

1. **Dual-entrypoint parity:** Every new analyzer in `tarski_core` must wire into **both**
   `check_vfs_raw` (whole-repository CLI/CI runs) and `check_file` (single-file overlay checks used
   by `tarski_lsp`), producing identical diagnostics and spans for the target file without leaking
   diagnostics from unrelated neighbor files.
2. **Exact `ByteSpan` & non-overlapping `TextEdit` discipline:** Populate `Diagnostic::span` with
   exact half-open UTF-8 `ByteSpan` ranges (`start <= end`, valid UTF-8 boundaries) so LSP squiggles
   highlight the offending token rather than defaulting to column `0`. Attach `Diagnostic::edits`
   strictly to mechanical, semantics-preserving rules (`rust-derive-sorted`, `rust-attribute-order`,
   `rust-mod-sorted`, `rust-item-spacing`, `ts-declaration-spacing`, `html-attr-sorted`,
   `css-property-order`, and `config-sorted`, preserving attached comments and leaving mid-list
   blank-line banners or duplicate-key blocks diagnostic-only); keep semantic rules (including
   `identifier-subword` and `filename-reserved-test-segment`) diagnostic-only.
3. **Single-parse per-language & cross-file graph architecture (`rules/`, `lang/`, `rust_graph/`,
   `toml_scan`, & `topology/`):**
   - **Shared rule engines (`rules/`):** Language-agnostic primitives with zero downward dependency
     on `lang/` or `topology/`: `comments` (comment scanning, banners/`TODO`, `is_test_like_path`),
     `naming` (zero-regex 2-stage subword tokenizer, `allowed_compounds` masking, monotonic
     `CompiledNamingPolicy` overlay, and diagnostic-only `identifier-subword` for AST identifiers,
     directory segments, code stems, and repo-owned non-code filenames), `ordering`
     (`ByteSpan`-aware monotonic visibility/constructor band checker), `stepdown` (`Ord`-tiered
     Tarjan Call-DAG Stepdown), `proofs`/`proof_symbols`/`proof_links` (`proof-ref:`, `**Symbols:**`
     parity, and `DocumentLink` resolution), `text_fix` (`LineIndex`, trivia attachment, and slot
     permutation), and `test_attributes` (`#[cfg(test)]` predicates).
   - **Hoisted crate/manifest graphs (`crate::rust_graph`, `crate::toml_scan`) & `topology/`:**
     `crate::rust_graph` (`rust_graph/{scan,visibility,deps}.rs`) provides the single-pass
     macro-token-aware production crate scanner powering `rust-mod-cycle`, `rust-test-only-pub`
     (top-level `pub(crate)`/`pub(super)` items with zero production callers outside the defining
     module and zero transitive signature exposure), and `rust-test-only-dep` (`Cargo.toml`
     `[dependencies]`/`[build-dependencies]` with zero production references) across both
     `check_vfs_domains` and `check_file`, sharing `crate::toml_scan` with `lang/` and `topology/`.
     `topology/` (`naming_and_budgets`, `strata_and_deps` + `strata_and_deps/python`, `target_dag`,
     `manifest_freshness`, `test_layout`, `prop_hygiene`, `toolchain_parity`, `doc_parity`,
     `config_sort`, `cspell`) enforces `max_dir_stems` (`dir-stems`, skipping configured
     `[general].binary_asset_extensions` consistently via `collect_dir_stems` across `tarski check`,
     `metrics`, and `digest`) and `no-empty-dir` in batch `check_vfs_raw`, plus file-scoped strata
     isolation, file budgets (also exempting `[general].binary_asset_extensions` with CLI/LSP
     `check_file` parity), code/non-code filename and directory-segment `identifier-subword` (with
     `allowed_directories` and ancestor waiver-target parity) and `filename-reserved-test-segment`
     checks, `doc-path-parity` (verifying repo-rooted inline-code paths across `AGENTS.md`,
     `README.md`, `.agents/`, and `docs/`), `duplicate-crate-sync` / `toolchain-parity` across all
     peer manifests (`.clippy.toml`, `deny.toml`, `mise.toml`, `.github/ci.toml`,
     `rust-toolchain.toml`, `.github/workflows/release.yaml`), `knip-contract-parity` (`knip.json`
     `!` production entry parity), `prod-test-exclusion` (`tsconfig.json` and `knip.json` `!`
     production `*_test.ts` / `**/testing/**` / `**/*_test/**` exclusion parity plus `#[cfg(test)]`
     enforcement on production Rust `mod` mounts targeting test paths), `test-helper-in-testing-dir`
     / `duplicate-test-layout` / `testing-dir-flat`, `cspell-dictionary-format` /
     `cspell-dictionary-parity` (`.cspell.json` <-> `tools/dictionaries/*.txt` lowercase `[a-z]+`
     format, sorting, and global-attachment parity), and `review-specialist-overlap` (pairwise
     disjointness across `[[review.specialists]]`) in both `check_vfs_raw` and `check_file`.
   - **Uniform language analyzers (`lang/`):** `lang.rs` dispatches each file once to its language
     analyzer (`css`, `html`, `markdown`, `python`, `rust`, `ts`), parsing `.rs`, `.ts`, `.py`,
     `.css`, and `.html` at most once per `check_vfs_raw` or `check_file` call. Adding a rule to any
     language follows one pattern: create `lang/<lang>/<rule>.rs` + `<rule>_test.rs` and invoke it
     from `lang/<lang>.rs`.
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
   - **Rust, TypeScript, & Python (`lang/rust*`, `lang/ts*`, `lang/python*`):** Single
     `syn::parse_file` per `.rs` file (`attribute_order`, `attributes`, `derives`, `docs`,
     `hygiene`, `imports`, `naming`, `outline`, `safety` — enforcing `rust-extern-c-no-panic`,
     `rust-no-string-error`, and `rust-redact-debug-secrets` (named struct/enum fields) across
     production `S0`/`S1` code — and `spacing`), single `oxc_parser::Parser` per `.ts` file
     (`outline`, `declaration_spacing`, `hygiene`, `class_encapsulation`, `identifier_case`,
     `naming`, `dom_and_url`, `no_side_effect_assert`, `pure_api_contract`), and single
     `ruff_python_parser` Python 3.15 parse per `.py` file (`syntax`, `outline`, `guards`,
     `hygiene`, `naming`), sharing `rules::comments`, `rules::naming`, `rules::ordering`, and
     `rules::stepdown` with symmetric non-test-suite outline scopes.
4. **Portability & directory-stem hygiene:** Keep `tools/tarski/**` and `tarski.toml` `100%`
   project-agnostic (`project-portability`), keep directories under `<= 12` logical stems (grouping
   analyzers into cohesive submodule folders rather than flat root files), keep every hand-authored
   file `<= 800` lines / `<= 46,080` bytes, and mount co-located `<stem>_test.rs` siblings testing
   both positive and negative cases (negative specimens strictly inside inline string literals or
   `.txtar` fixtures).
5. **Upfront legacy-scanner deletion on parser upgrades:** Whenever adopting a new AST parser or
   unifying a language analyzer into `tarski_core::lang`, grep the repository upfront for all
   replaced byte/line scanners, subprocess bridges, and dead helper modules and delete them in the
   first commit rather than leaving dormant fallback paths behind.

## Verification

1. Fast iteration: `just check-tarski` plus `just check-architecture` / `just check-lint` and
   `just metrics` (or incremental `just check --explain`).
2. Final gate: `just fix`, `just check`, and `just check-thresholds` (plus local Tier-3
   `just check-mutants-tarski` or `just check-mutants` before Round-1 `review-loop` when modifying
   non-trivial logic under `tools/tarski/crates/`, matching the Linux PR CI `check-mutants-tarski`
   gate).
