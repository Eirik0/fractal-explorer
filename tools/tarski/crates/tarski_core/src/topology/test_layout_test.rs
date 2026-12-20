use std::collections::BTreeSet;

use super::{check_colocated_tests_and_it_roots, check_test_layout_file};
use crate::config::load_config_from_vfs;
use crate::vfs::RepoVfs;

const MINIMAL_TARSKI_TOML: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"tarski_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"project.toml\"

[framework_topology]
shell_entrypoints = []
";

#[test]
fn detects_stale_shell_entrypoints_with_exact_spans_and_check_file_parity() {
  let project_toml = "\
[topology]
shell_entrypoints = [
  \"web-ui/src/covered.ts\",
  \"web-ui/src/covered_test.ts\",
  \"web-ui/src/live_shell.ts\",
  \"web-ui/src/missing.ts\",
  \"web-ui/src/types_only.ts\",
]
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_TARSKI_TOML),
    ("project.toml", project_toml),
    ("web-ui/src/covered.ts", "export function init(): number { return 1; }\n"),
    ("web-ui/src/covered_test.ts", "export const ok = 1;\n"),
    ("web-ui/src/live_shell.ts", "export function boot(): number { return 2; }\n"),
    ("web-ui/src/types_only.ts", "export interface Shape { readonly id: number; }\n"),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();

  let mut full_diags = Vec::new();
  check_colocated_tests_and_it_roots(&vfs, &cfg, &file_set, &mut full_diags).unwrap();
  let stale: Vec<_> = full_diags.iter().filter(|d| d.rule == "stale-shell-entrypoint").collect();
  assert_eq!(stale.len(), 4, "{stale:?}");
  assert!(
    !full_diags.iter().any(|d| d.rule == "colocated-test"),
    "active shell entrypoint must remain exempt from colocated-test: {full_diags:?}"
  );

  let mut by_entry = Vec::new();
  for diag in &stale {
    assert_eq!(diag.file, "project.toml");
    let span = diag.span.expect("stale-shell-entrypoint must attach exact byte span");
    let slice = &project_toml[span.start()..span.end()];
    by_entry.push((slice, diag.line, diag.message.as_str()));
  }
  assert_eq!(by_entry[0].0, "\"web-ui/src/covered.ts\"");
  assert_eq!(by_entry[0].1, 3);
  assert!(by_entry[0].2.contains("already has a covering test"), "{}", by_entry[0].2);

  assert_eq!(by_entry[1].0, "\"web-ui/src/covered_test.ts\"");
  assert_eq!(by_entry[1].1, 4);
  assert!(by_entry[1].2.contains("already a test path"), "{}", by_entry[1].2);

  assert_eq!(by_entry[2].0, "\"web-ui/src/missing.ts\"");
  assert_eq!(by_entry[2].1, 6);
  assert!(by_entry[2].2.contains("does not exist"), "{}", by_entry[2].2);

  assert_eq!(by_entry[3].0, "\"web-ui/src/types_only.ts\"");
  assert_eq!(by_entry[3].1, 7);
  assert!(by_entry[3].2.contains("no executable production code"), "{}", by_entry[3].2);

  let mut project_file_diags = Vec::new();
  check_test_layout_file(&vfs, &cfg, &file_set, "project.toml", &mut project_file_diags).unwrap();
  assert_eq!(project_file_diags, full_diags);

  let mut tarski_file_diags = Vec::new();
  check_test_layout_file(&vfs, &cfg, &file_set, "tarski.toml", &mut tarski_file_diags).unwrap();
  assert!(
    tarski_file_diags.is_empty(),
    "project.toml stale entries must not leak into tarski.toml check_file: {tarski_file_diags:?}"
  );
}

#[test]
fn reports_stale_framework_shell_entrypoints_on_tarski_toml_without_leaking_to_project_toml() {
  let tarski_toml = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"tarski_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"project.toml\"

[framework_topology]
shell_entrypoints = [
  \"tools/runner.py\",
]
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", tarski_toml),
    ("project.toml", "[topology]\nshell_entrypoints = []\n"),
    ("tools/runner.py", "def run() -> int:\n  return 1\n"),
    ("tools/runner_test.py", "def test_run() -> None:\n  assert True\n"),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();

  let mut full_diags = Vec::new();
  check_colocated_tests_and_it_roots(&vfs, &cfg, &file_set, &mut full_diags).unwrap();
  assert_eq!(full_diags.len(), 1, "{full_diags:?}");
  assert_eq!(full_diags[0].file, "tarski.toml");
  assert_eq!(full_diags[0].rule, "stale-shell-entrypoint");
  assert_eq!(full_diags[0].line, 12);
  let span = full_diags[0].span.expect("span on tarski.toml entry");
  assert_eq!(&tarski_toml[span.start()..span.end()], "\"tools/runner.py\"");

  let mut tarski_file_diags = Vec::new();
  check_test_layout_file(&vfs, &cfg, &file_set, "tarski.toml", &mut tarski_file_diags).unwrap();
  assert_eq!(tarski_file_diags, full_diags);

  let mut project_file_diags = Vec::new();
  check_test_layout_file(&vfs, &cfg, &file_set, "project.toml", &mut project_file_diags).unwrap();
  assert!(
    project_file_diags.is_empty(),
    "tarski.toml stale entry must not leak into project.toml check_file: {project_file_diags:?}"
  );
}

#[test]
fn detects_stale_shell_entrypoints_covered_by_suite_dirs_and_parent_tests() {
  let project_toml = "\
[topology]
shell_entrypoints = [
  \"crates/core/src/engine.rs\",
  \"crates/core/src/simd/avx.rs\",
]
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_TARSKI_TOML),
    ("project.toml", project_toml),
    ("crates/core/src/engine.rs", "pub fn run() -> u32 {\n  1\n}\n"),
    ("crates/core/src/engine_test/cases.rs", "#[test]\nfn run_ok() {}\n"),
    ("crates/core/src/simd.rs", "pub mod avx;\n"),
    ("crates/core/src/simd/avx.rs", "pub fn eval() -> u32 {\n  2\n}\n"),
    ("crates/core/src/simd_test.rs", "#[test]\nfn eval_ok() {}\n"),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();

  let vfs_diags: Vec<_> = crate::check_vfs(&vfs)
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "stale-shell-entrypoint")
    .collect();
  assert_eq!(vfs_diags.len(), 2, "{vfs_diags:?}");
  assert!(vfs_diags.iter().all(|d| d.file == "project.toml" && d.span.is_some()));

  let file_diags: Vec<_> = crate::check_file(&vfs, &cfg, "project.toml")
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "stale-shell-entrypoint")
    .collect();
  assert_eq!(file_diags, vfs_diags);
}
