use super::check_vfs;
use super::vfs::RepoVfs;

const MINIMAL_POLICY: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"repo_lint_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
";

#[test]
fn check_vfs_runs_in_memory_without_disk_io() {
  let vfs = RepoVfs::from_utf8_memory([
    ("repo_lint.toml", MINIMAL_POLICY),
    ("src/sample.rs", "pub fn alpha() -> u32 {\n  1\n}\n"),
    ("src/sample_test.rs", "#[test]\nfn alpha_works() {\n  assert_eq!(1, 1);\n}\n"),
  ]);
  let diags = check_vfs(&vfs).unwrap();
  assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
}
