# Repo Lint (VS Code Extension)

Zero-dependency Visual Studio Code client for `repo_lint lsp`.

## Features

- **Live single-file Stratum `S0` diagnostics:** Runs in-memory buffer analysis across Rust,
  TypeScript, CSS, HTML, TOML, JSON/JSONC, Markdown, and spelling dictionaries on every edit, plus
  single-file `tools.py_repo_lint` checks on open and save for Python buffers.
- **Deterministic Quick Fixes & Fix-All on Save:** Surfaces lightbulb `quickfix` actions and
  `source.fixAll.repo-lint` driven directly by verified `Diagnostic::edits`.
- **Clickable `proof-ref:` theorem links:** Resolves `<id>#<slug>` `proof-ref:` citations directly
  to their target Markdown proof document and `##` theorem heading line.
- **Lock-free shadow binary execution:** Copies the prebuilt `repo_lint` binary to an isolated
  shadow path before spawning `repo_lint lsp` (never invoking `cargo` from the editor or holding
  Windows file locks on `tools/repo_lint/target/`) and hot-reloads automatically when rebuilt.

## Setup

Build the `repo_lint` binary once in your workspace:

```sh
just check-s0
```

Package and install the `.vsix` archive locally:

```sh
just install-vsix
```
