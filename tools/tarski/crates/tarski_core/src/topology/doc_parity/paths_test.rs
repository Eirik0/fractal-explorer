use crate::config::TarskiConfig;
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

#[test]
fn flags_missing_repo_paths_while_exempting_globs_placeholders_fences_backlog_and_unchecked_roadmap()
 {
  let archive = r#"
-- crates/core/src/lib.rs --
pub fn ok() {}
-- tools/ci/config.py --
X = 1
-- tools/ci/detect.py --
Y = 2
-- .github/actions/setup-tool/action.yaml --
name: setup
-- docs/plans/backlog.md --
Exploratory idea referencing `crates/future_crate/src/missing.rs`.
-- docs/plans/roadmap.md --
# Roadmap
- [x] Shipped `crates/core/src/lib.rs` and stale `crates/core/src/deleted.rs`.
- [ ] Planned future work:
  - Add `crates/future_math/src/precision.rs` and `tools/future/missing.py`.
-- AGENTS.md --
Valid paths: `crates/core/src/lib.rs`, `crates/core/src/lib.rs:1`, `$/` + `$/.github/actions/setup-tool`,
`tools/ci/{config.py,detect.py}`, and `crates/core/src/`.
Build dir exempted: `tools/tarski/target/debug/bin` and `crates/.cache/out`.
Globs and placeholders exempted: `crates/*/src/*.rs`, `tools/<tool>/main.py`, `tools/{tool}/main.py`, `docs/$VAR/a.md`.
URLs exempted: `https://example.com/crates/not_a_path`.
Missing path `tools/ci/ghost.py`, missing dir `tools/ghost_dir/`, and missing brace
`tools/{ci,ghost_brace}/` fail.

```sh
echo "crates/ignored_in_fence/missing.rs"
```
-- README.md --
Valid `tools/ci/config.py`, invalid `docs/plans/nonexistent.md`.
-- .agents/skills/demo/SKILL.md --
Valid `crates/core/src/lib.rs`, invalid `.agents/skills/demo/missing_helper.py`.
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let config = TarskiConfig::default();

  let vfs_diagnostics: Vec<_> = crate::check_vfs_raw(&vfs, &config)
    .expect("check_vfs_raw")
    .into_iter()
    .filter(|d| d.rule == "doc-path-parity")
    .collect();
  assert_eq!(vfs_diagnostics.len(), 6, "{vfs_diagnostics:?}");
  assert!(
    vfs_diagnostics.iter().all(|d| d.span.is_some()),
    "every diagnostic must have a ByteSpan"
  );

  assert!(vfs_diagnostics.iter().any(|d| {
    d.file.as_str() == "docs/plans/roadmap.md" && d.message.contains("crates/core/src/deleted.rs")
  }));
  assert!(
    vfs_diagnostics
      .iter()
      .any(|d| d.file.as_str() == "AGENTS.md" && d.message.contains("tools/ci/ghost.py"))
  );
  assert!(
    vfs_diagnostics
      .iter()
      .any(|d| d.file.as_str() == "AGENTS.md" && d.message.contains("tools/ghost_dir/"))
  );
  assert!(
    vfs_diagnostics
      .iter()
      .any(|d| d.file.as_str() == "AGENTS.md" && d.message.contains("tools/ghost_brace/"))
  );
  assert!(
    vfs_diagnostics
      .iter()
      .any(|d| d.file.as_str() == "README.md" && d.message.contains("docs/plans/nonexistent.md"))
  );
  assert!(vfs_diagnostics.iter().any(|d| {
    d.file.as_str() == ".agents/skills/demo/SKILL.md"
      && d.message.contains(".agents/skills/demo/missing_helper.py")
  }));

  // Verify exact ByteSpan points to the offending path token and check_file matches check_vfs_raw.
  let agents_raw =
    vfs.read_utf8(&crate::diagnostics::RepoPath::new("AGENTS.md")).expect("AGENTS.md");
  let ghost_diagnostic = vfs_diagnostics
    .iter()
    .find(|d| d.file.as_str() == "AGENTS.md" && d.message.contains("tools/ci/ghost.py"))
    .expect("ghost.py diagnostic");
  let span = ghost_diagnostic.span.expect("span");
  assert_eq!(&agents_raw[span.start()..span.end()], "tools/ci/ghost.py");

  for target in [
    "AGENTS.md",
    "README.md",
    ".agents/skills/demo/SKILL.md",
    "docs/plans/roadmap.md",
    "docs/plans/backlog.md",
  ] {
    let target_path = crate::diagnostics::RepoPath::new(target);
    let expected: Vec<_> =
      vfs_diagnostics.iter().filter(|d| d.file == target_path).cloned().collect();
    let actual: Vec<_> = crate::check_file(&vfs, &config, &target_path)
      .expect("check_file")
      .into_iter()
      .filter(|d| d.rule == "doc-path-parity")
      .collect();
    assert_eq!(actual, expected, "check_file parity mismatch for {target}");
  }
}

#[test]
fn passes_when_all_governed_doc_paths_exist_on_disk() {
  let archive = r"
-- crates/core/src/lib.rs --
pub fn ok() {}
-- tools/tasks/run.py --
X = 1
-- AGENTS.md --
Read `crates/core/src/lib.rs` and `tools/tasks/run.py`.
-- docs/style/01_arch.md --
See `crates/core/src/lib.rs#L1` and `tools/tasks/`.
";
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let config = TarskiConfig::default();
  let diagnostics: Vec<_> = crate::check_vfs_raw(&vfs, &config)
    .expect("check_vfs_raw")
    .into_iter()
    .filter(|d| d.rule == "doc-path-parity")
    .collect();
  assert!(diagnostics.is_empty(), "expected zero diagnostics, got: {diagnostics:?}");
}
