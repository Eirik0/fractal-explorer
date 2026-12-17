# Tarski (VS Code Extension)

Zero-dependency Visual Studio Code client for `tarski lsp`.

## Features

- **Live single-file Stratum `S0` diagnostics:** Runs in-memory buffer analysis across Rust,
  TypeScript, Python, CSS, HTML, TOML, JSON/JSONC, Markdown, and spelling dictionaries on every
  edit.
- **Deterministic Quick Fixes & Fix-All on Save:** Surfaces lightbulb `quickfix` actions and
  `source.fixAll.tarski` driven directly by verified `Diagnostic::edits`.
- **Clickable `proof-ref:` theorem links:** Resolves `<id>#<slug>` `proof-ref:` citations directly
  to their target Markdown proof document and `##` theorem heading line.
- **Lock-free shadow binary execution:** Copies the prebuilt `tarski` binary to an isolated shadow
  path before spawning `tarski lsp` (never invoking `cargo` from the editor or holding Windows file
  locks on `tools/tarski/target/`) and hot-reloads automatically when rebuilt.

## Setup

Build the `tarski` binary once in your workspace:

```sh
just check-tarski
```

Package and install the `.vsix` archive locally:

```sh
just install-vsix
```
