use std::collections::BTreeSet;

use super::{
  check_colocated_tests_and_it_roots,
  check_test_layout_file,
  stale_shell_entrypoint_reason,
};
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
fn classifies_live_and_stale_shell_entrypoint_reasons_including_suites_and_parent_tests() {
  let project_toml = "\
[topology]
shell_entrypoints = [
  \"web-ui/src/live_shell.ts\",
]
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_TARSKI_TOML),
    ("project.toml", project_toml),
    ("web-ui/src/covered.ts", "export function init(): number { return 1; }\n"),
    ("web-ui/src/covered_test.ts", "export const ok = 1;\n"),
    ("web-ui/src/live_shell.ts", "export function boot(): number { return 2; }\n"),
    ("web-ui/src/types_only.ts", "export interface Shape { readonly id: number; }\n"),
    ("crates/core/src/engine.rs", "pub fn run() -> u32 {\n  1\n}\n"),
    ("crates/core/src/engine_test/cases.rs", "#[test]\nfn run_ok() {}\n"),
    ("crates/core/src/simd.rs", "pub mod avx;\n"),
    ("crates/core/src/simd/avx.rs", "pub fn eval() -> u32 {\n  2\n}\n"),
    ("crates/core/src/simd_test.rs", "#[test]\nfn eval_ok() {}\n"),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();

  assert_eq!(
    stale_shell_entrypoint_reason(&vfs, &file_set, "web-ui/src/live_shell.ts").unwrap(),
    None
  );
  assert_eq!(
    stale_shell_entrypoint_reason(&vfs, &file_set, "web-ui/src/covered.ts").unwrap(),
    Some("already has a covering test")
  );
  assert_eq!(
    stale_shell_entrypoint_reason(&vfs, &file_set, "web-ui/src/covered_test.ts").unwrap(),
    Some("is already a test path")
  );
  assert_eq!(
    stale_shell_entrypoint_reason(&vfs, &file_set, "web-ui/src/missing.ts").unwrap(),
    Some("does not exist in the repository")
  );
  assert_eq!(
    stale_shell_entrypoint_reason(&vfs, &file_set, "web-ui/src/types_only.ts").unwrap(),
    Some("contains no executable production code")
  );
  assert_eq!(
    stale_shell_entrypoint_reason(&vfs, &file_set, "crates/core/src/engine.rs").unwrap(),
    Some("already has a covering test")
  );
  assert_eq!(
    stale_shell_entrypoint_reason(&vfs, &file_set, "crates/core/src/simd/avx.rs").unwrap(),
    Some("already has a covering test")
  );

  let mut full_diags = Vec::new();
  check_colocated_tests_and_it_roots(&vfs, &cfg, &file_set, &mut full_diags).unwrap();
  assert!(
    full_diags.is_empty(),
    "active shell entrypoint and covered modules must pass colocated-test: {full_diags:?}"
  );

  let mut file_diags = Vec::new();
  check_test_layout_file(&vfs, &cfg, &file_set, "web-ui/src/live_shell.ts", &mut file_diags)
    .unwrap();
  assert!(file_diags.is_empty(), "{file_diags:?}");
}
