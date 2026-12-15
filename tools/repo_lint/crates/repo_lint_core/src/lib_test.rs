use super::config::load_config_from_vfs;
use super::vfs::RepoVfs;
use super::{check_file, check_vfs};

const MINIMAL_POLICY: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"repo_lint_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
max_file_lines = 10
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

#[test]
fn check_file_scopes_diagnostics_to_target_file_without_scanning_unrelated_files() {
  let vfs = RepoVfs::from_utf8_memory([
    ("repo_lint.toml", MINIMAL_POLICY),
    ("src/dirty_neighbor.rs", "// TODO: unrelated neighbor violation\npub fn neighbor() {}\n"),
    ("src/BadName.rs", "// TODO: local violation\npub fn target() {}\n"),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let diags = check_file(&vfs, &cfg, "./src\\BadName.rs").unwrap();
  assert!(diags.iter().all(|d| d.file == "src/BadName.rs"), "{diags:?}");
  assert!(diags.iter().any(|d| d.rule == "filename-snake-case"), "{diags:?}");
  assert!(diags.iter().any(|d| d.rule == "comment-hygiene"), "{diags:?}");

  let missing = check_file(&vfs, &cfg, "src/nonexistent.rs").unwrap();
  assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn check_file_runs_single_file_config_sort_prop_test_and_proof_symbol_rules() {
  let unsorted_policy = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"repo_lint_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100

[[thresholds]]
file = \"z.toml\"
format = \"toml\"
keys = [\"k\"]

[[thresholds]]
file = \"a.toml\"
format = \"toml\"
keys = [\"k\"]
";
  let vfs = RepoVfs::from_utf8_memory([
    ("repo_lint.toml", unsorted_policy),
    ("src/sample.rs", "pub fn alpha() -> u32 {\n  1\n}\n"),
    (
      "src/sample_test.rs",
      "use proptest::prelude::*;\nproptest! {\n  #[test]\n  fn unbounded_prop(x in 0_u32..10) {\n    prop_assert!(x < 10);\n  }\n}\n",
    ),
    (
      "docs/proofs/math_01_demo.md",
      "# Demo\n\n## Broken Symbol Theorem\n\n**Symbols:** `missing_symbol` in `src/sample.rs`.\n\nProof.\n",
    ),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();

  let cfg_diags = check_file(&vfs, &cfg, "repo_lint.toml").unwrap();
  assert!(cfg_diags.iter().any(|d| d.rule == "config-sorted"), "{cfg_diags:?}");

  let prop_diags = check_file(&vfs, &cfg, "src/sample_test.rs").unwrap();
  assert!(prop_diags.iter().any(|d| d.rule == "prop-case-bound"), "{prop_diags:?}");

  let proof_diags = check_file(&vfs, &cfg, "docs/proofs/math_01_demo.md").unwrap();
  assert!(proof_diags.iter().any(|d| d.rule == "proof-symbol-parity"), "{proof_diags:?}");
}

#[test]
fn check_file_and_check_vfs_emit_css_diagnostics_with_spans() {
  let css_src = ".btn { color: var(--missing) !important; }\n";
  let vfs = RepoVfs::from_utf8_memory([
    ("repo_lint.toml", MINIMAL_POLICY),
    ("ui/tokens.css", ":root { --accent: #fff; }\n"),
    ("ui/app.css", css_src),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();

  let file_diags = check_file(&vfs, &cfg, "ui/app.css").unwrap();
  assert!(
    file_diags.iter().any(|d| d.rule == "css-no-important" && d.span.is_some()),
    "{file_diags:?}"
  );
  assert!(
    file_diags.iter().any(|d| d.rule == "css-var-parity" && d.span.is_some()),
    "{file_diags:?}"
  );

  let vfs_diags = check_vfs(&vfs).unwrap();
  assert!(vfs_diags.iter().any(|d| d.file == "ui/app.css" && d.rule == "css-no-important"));
  assert!(vfs_diags.iter().any(|d| d.file == "ui/app.css" && d.rule == "css-var-parity"));
}

#[test]
fn check_file_and_check_vfs_emit_html_diagnostics_with_spans() {
  let html_src = "<!doctype html>\n<html lang=\"en\"><head><title>T</title></head><body><main><button type=\"button\" data-tab-target=\"#ghost\">Go</button></main></body></html>\n";
  let vfs =
    RepoVfs::from_utf8_memory([("repo_lint.toml", MINIMAL_POLICY), ("ui/index.html", html_src)]);
  let cfg = load_config_from_vfs(&vfs).unwrap();

  let file_diags = check_file(&vfs, &cfg, "ui/index.html").unwrap();
  assert!(
    file_diags.iter().any(|d| d.rule == "html-tab-target-parity" && d.span.is_some()),
    "{file_diags:?}"
  );

  let vfs_diags = check_vfs(&vfs).unwrap();
  assert!(
    vfs_diags.iter().any(|d| d.file == "ui/index.html" && d.rule == "html-tab-target-parity")
  );
}

#[test]
fn check_file_and_check_vfs_emit_ts_ast_rule_diagnostics_with_spans() {
  let ts_src = "export class Demo {\n  private secret = 1;\n  constructor() {}\n}\n";
  let vfs = RepoVfs::from_utf8_memory([("repo_lint.toml", MINIMAL_POLICY), ("ui/demo.ts", ts_src)]);
  let cfg = load_config_from_vfs(&vfs).unwrap();

  let file_diags = check_file(&vfs, &cfg, "ui/demo.ts").unwrap();
  assert!(
    file_diags.iter().any(|d| d.rule == "ts-class-encapsulation" && d.span.is_some()),
    "{file_diags:?}"
  );
  assert!(
    file_diags.iter().any(|d| d.rule == "ts-declaration-spacing" && d.span.is_some()),
    "{file_diags:?}"
  );

  let vfs_diags = check_vfs(&vfs).unwrap();
  assert!(vfs_diags.iter().any(|d| d.file == "ui/demo.ts" && d.rule == "ts-class-encapsulation"));
}
