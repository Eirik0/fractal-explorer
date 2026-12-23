use super::check_doc_command_parity;
use crate::config::TarskiConfig;
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

#[test]
fn verifies_just_recipes_and_aliases_while_ignoring_flags_versions_placeholders_and_private_helpers()
 {
  let archive = r#"
-- justfile --
alias run := run-server-release
alias run-dev := run-server-dev

check:
  cargo test

check-mutants:
  uv run --locked python -m tools.tasks.mutants

run-server-release *args:
  cargo run -- {{args}}

run-server-dev *args:
  python -m tools.launcher.dev {{args}}

[env("CLIPPY_CONF_DIR", ".")]
[private]
check-s0-fast:
  cargo test
-- AGENTS.md --
Run `just check`, `just run -- --port 9000`, `just >= 1.57.0`, `just --dump`, and `just <recipe>`.
Chained PowerShell: `just run-dev --no-open; if ($LastExitCode -eq 0) { just check }`.
Prose inside code span `// just a comment` is ignored.
Stale span `just missing-cmd` and private helper `just check-s0-fast` must fail.
-- README.md --
```sh
$ just run
just stale-shell-cmd # trailing comment
```
```rust
let msg = "just ignored_in_rust_fence";
```
-- docs/style/02_testing.md --
Live recipe `just check-mutants` passes, while unknown `just nonexistent-style-cmd` must fail.
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let mut diagnostics = Vec::new();
  let config = TarskiConfig::default();
  check_doc_command_parity(&vfs, &config, &mut diagnostics).expect("doc parity");

  let flagged: Vec<(&str, &str)> =
    diagnostics.iter().map(|d| (d.file.as_str(), d.message.as_str())).collect();
  assert_eq!(diagnostics.len(), 4, "{flagged:?}");
  assert!(diagnostics.iter().all(|d| d.rule == "doc-command-parity"));
  assert!(
    diagnostics
      .iter()
      .any(|d| d.file.as_str() == "AGENTS.md" && d.message.contains("just missing-cmd"))
  );
  assert!(
    diagnostics
      .iter()
      .any(|d| d.file.as_str() == "AGENTS.md" && d.message.contains("just check-s0-fast"))
  );
  assert!(
    diagnostics
      .iter()
      .any(|d| d.file.as_str() == "README.md" && d.message.contains("just stale-shell-cmd"))
  );
  assert!(diagnostics.iter().any(|d| {
    d.file.as_str() == "docs/style/02_testing.md"
      && d.message.contains("just nonexistent-style-cmd")
  }));
}
