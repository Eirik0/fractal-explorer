use std::collections::BTreeSet;

use super::{
  check_colocated_tests_and_it_roots,
  check_prod_tsconfig_test_exclusions,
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
    ("crates/core/src/engine_test/cases_test.rs", "#[test]\nfn run_ok() {}\n"),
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

#[test]
fn enforces_testing_subfolder_for_helpers_orphan_helper_tests_and_no_split_coexistence() {
  let project_toml = "\
[[targets]]
id = \"s1-core\"
paths = [\"crates/**\"]
stratum = \"s1\"
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_TARSKI_TOML),
    ("project.toml", project_toml),
    ("web-ui/src/panel.ts", "export function show(): number { return 1; }\n"),
    ("web-ui/src/panel_test.ts", "export const ok = 1;\n"),
    ("web-ui/src/panel_test/extra_test.ts", "export const extra = 1;\n"),
    ("web-ui/src/panel_test/testing/fake_dom.ts", "export const dupFake = 1;\n"),
    ("crates/core/src/parser.rs", "pub fn parse() -> u32 { 1 }\n"),
    ("crates/core/src/parser_test/main_test.rs", "#[test]\nfn ok() {}\n"),
    ("crates/core/src/parser_test/testing.rs", "pub(super) mod fake_clock;\n"),
    ("crates/core/src/parser_test/testing/fake_clock.rs", "pub(super) const TICK: u32 = 1;\n"),
    ("crates/core/src/bare.rs", "pub fn run() -> u32 { 1 }\n"),
    ("crates/core/src/bare_test/main_test.rs", "#[test]\nfn ok() {}\n"),
    ("crates/core/src/bare_test/testing.rs", "pub(super) const STRAY: u32 = 1;\n"),
    ("crates/core/src/testing.rs", "pub(crate) mod orphan;\n"),
    ("crates/impure/src/testing.rs", "pub(crate) mod clock;\npub(crate) fn stray() {}\n"),
    ("crates/impure/src/testing/clock.rs", "pub(crate) const TICK: u32 = 1;\n"),
    ("crates/core/tests/it/testing/nested/helper.rs", "pub const BAD: u32 = 1;\n"),
    ("tools/cli/tests/it/cli_test.rs", "#[test]\nfn s0_it_ok() {}\n"),
    ("tests/it/main.rs", "#[test]\nfn root_it_ok() {}\n"),
    ("web-ui/src/only_fake.ts", "export function run(): number { return 1; }\n"),
    ("web-ui/src/only_fake_test/testing/fake_dom.ts", "export const fake = 1;\n"),
    ("web-ui/src/only_fake_test/testing/fake_dom_test.ts", "export const ok = 1;\n"),
    ("web-ui/tests/bundle_smoke/flat_helper.ts", "export const bad = 1;\n"),
    ("web-ui/tests/bundle_smoke/testing/orphan_fake_test.ts", "export const bad = 1;\n"),
    ("web-ui/src/testing/fake_dom_test/part_test.ts", "export const badNested = 1;\n"),
    ("web-ui/tests/bundle_smoke/testing/nested/sub_fake.ts", "export const badSub = 1;\n"),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();
  let mut diags = Vec::new();
  check_colocated_tests_and_it_roots(&vfs, &cfg, &file_set, &mut diags).unwrap();

  assert!(
    diags.iter().any(|d| d.rule == "duplicate-test-layout" && d.file == "web-ui/src/panel_test/extra_test.ts"),
    "{diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.rule == "duplicate-test-layout"
      && d.file == "web-ui/src/panel_test/testing/fake_dom.ts"),
    "<stem>_test/testing/* must also flag duplicate-test-layout against <stem>_test.*: {diags:?}"
  );
  assert!(
    !diags.iter().any(|d| d.file.starts_with("crates/core/src/parser")
      || d.file == "tests/it/main.rs"
      || d.file == "tools/cli/tests/it/cli_test.rs"),
    "Rust 2024 <stem>_test/testing.rs router and Cargo tests/it/** suites must pass: {diags:?}"
  );
  for bad_router in [
    "crates/core/src/bare_test/testing.rs",
    "crates/core/src/testing.rs",
    "crates/impure/src/testing.rs",
  ] {
    assert!(
      diags.iter().any(|d| d.rule == "test-helper-in-testing-dir" && d.file == bad_router),
      "expected test-helper-in-testing-dir on {bad_router}: {diags:?}"
    );
  }
  assert!(
    diags
      .iter()
      .any(|d| d.rule == "testing-dir-flat"
        && d.file == "crates/core/tests/it/testing/nested/helper.rs"),
    "S1 tests/it/testing/** must still enforce testing-dir-flat: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.rule == "colocated-test" && d.file == "web-ui/src/only_fake.ts"),
    "helper test inside testing/ must not count as owner module's covering test: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.rule == "test-helper-in-testing-dir"
      && d.file == "web-ui/tests/bundle_smoke/flat_helper.ts"),
    "{diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.rule == "orphan-test"
      && d.file == "web-ui/tests/bundle_smoke/testing/orphan_fake_test.ts"),
    "{diags:?}"
  );
  for nested_path in [
    "web-ui/src/testing/fake_dom_test/part_test.ts",
    "web-ui/tests/bundle_smoke/testing/nested/sub_fake.ts",
  ] {
    let nested_diags: Vec<_> = diags.iter().filter(|d| d.file == nested_path).collect();
    assert_eq!(
      nested_diags.len(),
      1,
      "expected only testing-dir-flat for {nested_path}: {diags:?}"
    );
    assert_eq!(nested_diags[0].rule, "testing-dir-flat");
  }

  let mut single_diags = Vec::new();
  check_test_layout_file(
    &vfs,
    &cfg,
    &file_set,
    "web-ui/tests/bundle_smoke/flat_helper.ts",
    &mut single_diags,
  )
  .unwrap();
  assert_eq!(single_diags.len(), 1);
  assert_eq!(single_diags[0].rule, "test-helper-in-testing-dir");

  let mut nested_single_diags = Vec::new();
  check_test_layout_file(
    &vfs,
    &cfg,
    &file_set,
    "web-ui/src/testing/fake_dom_test/part_test.ts",
    &mut nested_single_diags,
  )
  .unwrap();
  assert_eq!(nested_single_diags.len(), 1);
  assert_eq!(nested_single_diags[0].rule, "testing-dir-flat");
}

#[test]
fn probes_root_relative_and_flat_tsconfig_globs_without_fabricating_src_prefix() {
  let project_toml = "\
[topology]
production_tsconfigs = [
  \"pkg-a/tsconfig.json\",
  \"pkg-b/tsconfig.json\",
  \"pkg-c/tsconfig.json\",
  \"pkg-d/tsconfig.json\",
]
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_TARSKI_TOML),
    ("project.toml", project_toml),
    (
      "pkg-a/tsconfig.json",
      "{\"include\":[\"./**/*.ts\"],\"exclude\":[\"src/**/*_test.ts\",\"src/**/testing/**\",\"src/**/*_test/**\"]}\n",
    ),
    (
      "pkg-b/tsconfig.json",
      "{\"include\":[\"./**/*.ts\"],\"exclude\":[\"./**/*_test.ts\",\"./testing/**\",\"./**/*_test/**\"]}\n",
    ),
    ("pkg-c/tsconfig.json", "{\"include\":[\"*.ts\"],\"exclude\":[\"unrelated.ts\"]}\n"),
    ("pkg-d/tsconfig.json", "{\"include\":[\"*.ts\"],\"exclude\":[\"*_test.ts\"]}\n"),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();
  let mut diags = Vec::new();
  check_prod_tsconfig_test_exclusions(&vfs, &cfg, &file_set, &mut diags).unwrap();
  let flagged: Vec<&str> = diags.iter().map(|d| d.file.as_str()).collect();
  assert_eq!(
    flagged,
    vec!["pkg-a/tsconfig.json", "pkg-b/tsconfig.json", "pkg-c/tsconfig.json"],
    "{diags:?}"
  );
}
