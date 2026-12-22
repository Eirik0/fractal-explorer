use std::collections::BTreeSet;

use super::{check_manifest_freshness, check_manifest_freshness_file};
use crate::config::load_config_from_vfs;
use crate::vfs::RepoVfs;

const LIVE_TARSKI_TOML: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"tarski_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"project.toml\"

[framework_topology]
allowed_suppression_paths = [\"tools/decode.py\"]
checked_dir_roots = [\"tools\"]
portable_roots = [\"tools/**\"]
shell_entrypoints = [\"tools/live_cli.py\"]

[proofs]
dir = \"docs/proofs\"

[[thresholds]]
file = \".rustfmt.toml\"
format = \"toml\"
keys = [\"max_width\"]
";

const LIVE_PROJECT_TOML: &str = "\
[project]
banned_project_identifiers = [\"demo_widget\"]
portable_exempt_paths = [\"tools/dictionaries/**\"]
ui_bundle_dir = \"target/ui-dist\"

[topology]
allowed_suppression_paths = [\"web-ui/src/transport.ts\"]
checked_dir_roots = [\"crates\"]
host_packages = [\"crates/app_server\"]
peer_family_dirs = [\"crates/app_core/src\"]
production_tsconfigs = [\"web-ui/tsconfig.json\"]
shell_entrypoints = [\"web-ui/src/live_shell.ts\"]
zero_dep_npm_packages = [\"web-ui/package.json\"]

[topology.s1_crate_allowed_deps]
app_core = []
app_server = [\"serde\"]

[[targets]]
cargo_manifest = \"crates/app_core/Cargo.toml\"
cargo_package = \"app_core\"
id = \"app-core\"
paths = [\"crates/app_core/**\"]
stratum = \"s1\"

[[targets]]
cargo_manifest = \"crates/app_server/Cargo.toml\"
cargo_package = \"app_server\"
deps = [\"app-core\"]
id = \"app-server\"
paths = [\"crates/app_server/**\"]
stratum = \"s1\"

[[targets]]
cargo_manifest = \"tools/Cargo.toml\"
cargo_package = \"tool_cli\"
exclude_paths = [\"tools/dictionaries/**\"]
id = \"tools\"
paths = [\"tools/**\"]
stratum = \"s0\"

[[contracts]]
constants = [\"VER\"]
output = \"web-ui/src/protocol_api.ts\"
sources = [\"crates/app_core/src/lib.rs\"]
types = []

[launcher]
backend_bin = \"demo_bin\"
frontend_dir = \"web-ui/src\"

[wasm]
package = \"app_core\"
single_target_dir = \"target/wasm-single\"

[release]
binary_name = \"demo_bin\"
trigger_paths = [\"Cargo.toml\"]
trigger_targets = [\"app-server\"]

[release.pages]
manifest_path = \"Cargo.toml\"
trigger_paths = [\"Cargo.toml\"]
trigger_targets = [\"app-core\"]

[[release.subprojects]]
id = \"tools\"
manifest_path = \"tools/Cargo.toml\"
trigger_paths = [\"tools/**\"]
trigger_targets = [\"tools\"]

[review]
constant_buckets = [\"crates/\"]
overlay_path = \".agents/review_overlay.md\"
peer_constant_dirs = [\"crates/app_core/src/\"]
reading_sub_paths = [\"web-ui/src/\"]
structural_triggers = [\"project.toml\"]

[[review.roadmaps]]
path = \"docs/plans/roadmap.md\"

[[review.specialists]]
exclude_patterns = [\"web-ui/src/transport.ts\"]
id = \"ui-layout-css-a11y\"
patterns = [\"web-ui/src/**\"]
";

fn live_repo_entries() -> Vec<(&'static str, &'static str)> {
  vec![
    (".agents/review_overlay.md", "# Overlay\n"),
    (".rustfmt.toml", "max_width = 100\n"),
    (
      "Cargo.toml",
      "[workspace]\nmembers = [\"crates/app_core\", \"crates/app_server\"]\nexclude = [\"tools\"]\n",
    ),
    ("docs/plans/roadmap.md", "# Roadmap\n"),
    ("docs/proofs/math_01.md", "# Math\n"),
    ("project.toml", LIVE_PROJECT_TOML),
    ("tarski.toml", LIVE_TARSKI_TOML),
    ("tools/Cargo.toml", "[package]\nname = \"tool_cli\"\nversion = \"0.1.0\"\n"),
    ("tools/src/main.rs", "fn main() {}\n"),
    (
      "tools/decode.py",
      "def load(x: object) -> object:\n  return x  # pyright: ignore[reportAny]\n",
    ),
    ("tools/live_cli.py", "def main() -> int:\n  return 0\n"),
    ("tools/dictionaries/domain.txt", "demo_widget\n"),
    ("crates/app_core/Cargo.toml", "[package]\nname = \"app_core\"\nversion = \"0.1.0\"\n"),
    ("crates/app_core/src/lib.rs", "pub const VER: u32 = 1;\n"),
    (
      "crates/app_server/Cargo.toml",
      "[package]\nname = \"app_server\"\nversion = \"0.1.0\"\n\n[[bin]]\nname = \"demo_bin\"\npath = \"src/main.rs\"\n\n[dependencies]\napp_core = { path = \"../app_core\" }\nserde = \"1.0\"\n",
    ),
    ("crates/app_server/src/main.rs", "fn main() {}\n"),
    ("web-ui/package.json", "{}\n"),
    ("web-ui/tsconfig.json", "{\"include\":[\"src/**\"],\"exclude\":[\"**/*_test.ts\"]}\n"),
    ("web-ui/src/live_shell.ts", "export function boot(): number { return 1; }\n"),
    ("web-ui/src/protocol_api.ts", "export const VER = 1;\n"),
    (
      "web-ui/src/transport.ts",
      "export function cast(v: unknown): number {\n  return v as unknown as number;\n}\n",
    ),
  ]
}

#[test]
fn passes_when_all_project_and_tarski_manifest_entries_are_live() {
  let vfs = RepoVfs::from_utf8_memory(live_repo_entries());
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();

  let mut diags = Vec::new();
  check_manifest_freshness(&vfs, &cfg, &file_set, &mut diags).unwrap();
  assert!(diags.is_empty(), "expected zero staleness diagnostics on live repo: {diags:?}");
}

#[test]
fn detects_all_five_stale_rules_with_exact_counts_spans_and_check_file_parity() {
  let stale_project = "\
[project]
banned_project_identifiers = [\"demo_widget\"]
portable_exempt_paths = [
  \"tools/missing/**\",
  \"docs/plans/**\",
  \"tools/dictionaries/**\",
]

[topology]
allowed_suppression_paths = [
  \"web-ui/src/missing.ts\",
  \"web-ui/src/transport.ts\",
  \"web-ui/src/transport_test.ts\",
]
checked_dir_roots = [\"missing_root\"]
host_packages = [\"crates/ghost_host\"]
peer_family_dirs = [\"crates/missing_family\"]
production_tsconfigs = [\"web-ui/missing.tsconfig.json\"]
shell_entrypoints = [
  \"web-ui/src/live_shell.ts\",
  \"web-ui/src/transport.ts\",
  \"web-ui/src/transport_test.ts\",
  \"web-ui/src/missing_shell.ts\",
  \"web-ui/src/types_only.ts\",
]
zero_dep_npm_packages = [\"web-ui/missing.package.json\"]

[topology.s1_crate_allowed_deps]
app_server = [\"serde\", \"unused_dep\"]
ghost_crate = []

[[targets]]
cargo_manifest = \"crates/app_core/Cargo.toml\"
cargo_package = \"app_server\"
exclude_paths = [\"crates/app_core/nonexistent/**\"]
id = \"app-core\"
paths = [\"crates/app_core/**\", \"crates/dead_glob/**\"]
stratum = \"s1\"

[[targets]]
cargo_package = \"ghost_target_pkg\"
id = \"app-server\"
paths = [\"crates/app_server/**\"]
stratum = \"s1\"

[[contracts]]
constants = [\"VER\"]
output = \"web-ui/src/missing_api.ts\"
sources = [\"crates/app_core/src/missing.rs\"]
types = []

[launcher]
backend_bin = \"tool_cli\"
frontend_dir = \"web-ui/missing_dir\"

[wasm]
package = \"tool_cli\"

[release]
binary_name = \"app_server\"
trigger_paths = [\"MISSING_FILE\"]
trigger_targets = [\"ghost-target\"]

[release.pages]
manifest_path = \"missing/Cargo.toml\"
trigger_paths = [\"missing_pages/**\"]
trigger_targets = [\"ghost-pages-target\"]

[[release.subprojects]]
id = \"sub\"
manifest_path = \"sub/Cargo.toml\"
trigger_paths = [\"sub/**\"]
trigger_targets = [\"ghost-sub-target\"]

[review]
constant_buckets = [\"missing_bucket/\"]
overlay_path = \".agents/missing_overlay.md\"
peer_constant_dirs = [\"missing_peer/\"]
reading_sub_paths = [\"missing_reading/\"]
structural_triggers = [\"missing_trigger/**\"]

[[review.roadmaps]]
path = \"docs/plans/missing_roadmap.md\"

[[review.specialists]]
exclude_patterns = [\"web-ui/src/does_not_exist/**\"]
id = \"ui-layout-css-a11y\"
patterns = [\"web-ui/src/**\", \"web-ui/dead_specialist/**\"]
";
  let stale_tarski = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"tarski_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"project.toml\"

[framework_topology]
allowed_suppression_paths = [\"tools/decode.py\"]
checked_dir_roots = [\"missing_fw_root\"]
peer_family_dirs = [\"missing_fw_peer\"]
portable_roots = [\"tools/**\", \"missing_portable/**\"]
shell_entrypoints = [\"tools/live_cli.py\", \"tools/covered.py\"]

[proofs]
dir = \"docs/missing_proofs\"

[[thresholds]]
file = \".missing.toml\"
format = \"toml\"
keys = [\"k\"]
";

  let vfs = RepoVfs::from_utf8_memory(live_repo_entries())
    .with_overlay("project.toml", stale_project.as_bytes().to_vec())
    .with_overlay("tarski.toml", stale_tarski.as_bytes().to_vec())
    .with_overlay("tools/dictionaries/domain.txt", b"generic_term_only\n".to_vec())
    .with_overlay("tools/decode.py", b"def load(x: object) -> object:\n  return x\n".to_vec())
    .with_overlay("tools/covered.py", b"def run() -> int:\n  return 1\n".to_vec())
    .with_overlay("tools/covered_test.py", b"def test_run() -> None:\n  assert True\n".to_vec())
    .with_overlay(
      "web-ui/src/transport.ts",
      b"export function clean(v: number): number {\n  return v;\n}\n".to_vec(),
    )
    .with_overlay("web-ui/src/transport_test.ts", b"export const ok = 1;\n".to_vec())
    .with_overlay(
      "web-ui/src/types_only.ts",
      b"export interface Shape { readonly id: number; }\n".to_vec(),
    );

  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();

  let mut full_diags = Vec::new();
  check_manifest_freshness(&vfs, &cfg, &file_set, &mut full_diags).unwrap();

  let rules: BTreeSet<&str> = full_diags.iter().map(|d| d.rule.as_str()).collect();
  assert_eq!(
    rules,
    BTreeSet::from([
      "stale-manifest-path",
      "stale-portable-exemption",
      "stale-s1-allowed-dep",
      "stale-shell-entrypoint",
      "stale-suppression-exemption",
    ]),
    "{full_diags:?}"
  );

  let project_expected: &[(&str, &str, &str)] = &[
    ("stale-manifest-path", "tools/missing/**", "\"tools/missing/**\""),
    ("stale-portable-exemption", "docs/plans/**", "\"docs/plans/**\""),
    ("stale-portable-exemption", "tools/dictionaries/**", "\"tools/dictionaries/**\""),
    ("stale-manifest-path", "web-ui/src/missing.ts", "\"web-ui/src/missing.ts\""),
    ("stale-suppression-exemption", "web-ui/src/transport.ts", "\"web-ui/src/transport.ts\""),
    (
      "stale-suppression-exemption",
      "web-ui/src/transport_test.ts",
      "\"web-ui/src/transport_test.ts\"",
    ),
    ("stale-manifest-path", "missing_root", "\"missing_root\""),
    ("stale-manifest-path", "crates/ghost_host", "\"crates/ghost_host\""),
    ("stale-manifest-path", "crates/missing_family", "\"crates/missing_family\""),
    ("stale-manifest-path", "web-ui/missing.tsconfig.json", "\"web-ui/missing.tsconfig.json\""),
    ("stale-shell-entrypoint", "web-ui/src/transport.ts", "\"web-ui/src/transport.ts\""),
    ("stale-shell-entrypoint", "web-ui/src/transport_test.ts", "\"web-ui/src/transport_test.ts\""),
    ("stale-shell-entrypoint", "web-ui/src/missing_shell.ts", "\"web-ui/src/missing_shell.ts\""),
    ("stale-shell-entrypoint", "web-ui/src/types_only.ts", "\"web-ui/src/types_only.ts\""),
    ("stale-manifest-path", "web-ui/missing.package.json", "\"web-ui/missing.package.json\""),
    ("stale-s1-allowed-dep", "unused_dep", "\"unused_dep\""),
    ("stale-s1-allowed-dep", "ghost_crate", "ghost_crate"),
    ("stale-manifest-path", "crates/dead_glob/**", "\"crates/dead_glob/**\""),
    ("stale-manifest-path", "crates/app_core/nonexistent/**", "\"crates/app_core/nonexistent/**\""),
    ("stale-manifest-path", "does not match `[package].name` 'app_core'", "\"app_server\""),
    ("stale-manifest-path", "ghost_target_pkg", "\"ghost_target_pkg\""),
    ("stale-manifest-path", "web-ui/src/missing_api.ts", "\"web-ui/src/missing_api.ts\""),
    ("stale-manifest-path", "crates/app_core/src/missing.rs", "\"crates/app_core/src/missing.rs\""),
    ("stale-manifest-path", "[launcher].backend_bin", "\"tool_cli\""),
    ("stale-manifest-path", "web-ui/missing_dir", "\"web-ui/missing_dir\""),
    ("stale-manifest-path", "[wasm].package", "\"tool_cli\""),
    ("stale-manifest-path", "[release].binary_name", "\"app_server\""),
    ("stale-manifest-path", "MISSING_FILE", "\"MISSING_FILE\""),
    ("stale-manifest-path", "ghost-target", "\"ghost-target\""),
    ("stale-manifest-path", "missing/Cargo.toml", "\"missing/Cargo.toml\""),
    ("stale-manifest-path", "missing_pages/**", "\"missing_pages/**\""),
    ("stale-manifest-path", "ghost-pages-target", "\"ghost-pages-target\""),
    ("stale-manifest-path", "sub/Cargo.toml", "\"sub/Cargo.toml\""),
    ("stale-manifest-path", "sub/**", "\"sub/**\""),
    ("stale-manifest-path", "ghost-sub-target", "\"ghost-sub-target\""),
    ("stale-manifest-path", "missing_bucket/", "\"missing_bucket/\""),
    ("stale-manifest-path", ".agents/missing_overlay.md", "\".agents/missing_overlay.md\""),
    ("stale-manifest-path", "missing_peer/", "\"missing_peer/\""),
    ("stale-manifest-path", "missing_reading/", "\"missing_reading/\""),
    ("stale-manifest-path", "missing_trigger/**", "\"missing_trigger/**\""),
    ("stale-manifest-path", "docs/plans/missing_roadmap.md", "\"docs/plans/missing_roadmap.md\""),
    ("stale-manifest-path", "web-ui/dead_specialist/**", "\"web-ui/dead_specialist/**\""),
    ("stale-manifest-path", "web-ui/src/does_not_exist/**", "\"web-ui/src/does_not_exist/**\""),
  ];
  let tarski_expected: &[(&str, &str, &str)] = &[
    ("stale-suppression-exemption", "tools/decode.py", "\"tools/decode.py\""),
    ("stale-manifest-path", "missing_fw_root", "\"missing_fw_root\""),
    ("stale-manifest-path", "missing_fw_peer", "\"missing_fw_peer\""),
    ("stale-manifest-path", "missing_portable/**", "\"missing_portable/**\""),
    ("stale-shell-entrypoint", "tools/covered.py", "\"tools/covered.py\""),
    ("stale-manifest-path", "docs/missing_proofs", "\"docs/missing_proofs\""),
    ("stale-manifest-path", ".missing.toml", "\".missing.toml\""),
  ];

  assert_eq!(
    full_diags.len(),
    project_expected.len() + tarski_expected.len(),
    "exact diagnostic count must match with zero false positives on live entries: {full_diags:?}"
  );

  for &(rule, needle, literal) in project_expected {
    let diag = full_diags
      .iter()
      .find(|d| d.file == "project.toml" && d.rule == rule && d.message.contains(needle))
      .unwrap_or_else(|| {
        panic!("missing expected project.toml diagnostic ({rule}, {needle}): {full_diags:?}")
      });
    let sp = diag.span.expect("project.toml staleness diagnostic must carry exact ByteSpan");
    assert_eq!(&stale_project[sp.start()..sp.end()], literal, "span mismatch for {diag:?}");
  }
  for &(rule, needle, literal) in tarski_expected {
    let diag = full_diags
      .iter()
      .find(|d| d.file == "tarski.toml" && d.rule == rule && d.message.contains(needle))
      .unwrap_or_else(|| {
        panic!("missing expected tarski.toml diagnostic ({rule}, {needle}): {full_diags:?}")
      });
    let sp = diag.span.expect("tarski.toml staleness diagnostic must carry exact ByteSpan");
    assert_eq!(&stale_tarski[sp.start()..sp.end()], literal, "span mismatch for {diag:?}");
  }

  let mut project_file_diags = Vec::new();
  check_manifest_freshness_file(&vfs, &cfg, &file_set, "project.toml", &mut project_file_diags)
    .unwrap();
  let expected_project: Vec<_> =
    full_diags.iter().filter(|d| d.file == "project.toml").cloned().collect();
  assert_eq!(project_file_diags, expected_project);

  let mut tarski_file_diags = Vec::new();
  check_manifest_freshness_file(&vfs, &cfg, &file_set, "tarski.toml", &mut tarski_file_diags)
    .unwrap();
  let expected_tarski: Vec<_> =
    full_diags.iter().filter(|d| d.file == "tarski.toml").cloned().collect();
  assert_eq!(tarski_file_diags, expected_tarski);
}

#[test]
fn resolves_implicit_cargo_bins_respects_autobins_and_skips_claimed_bin_paths() {
  let project_toml = "\
[launcher]
backend_bin = \"nested_cli\"

[release]
binary_name = \"root_app\"
";
  let cargo_toml = "\
[package]
name = \"root_app\"
version = \"0.1.0\"

[[bin]]
name = \"renamed_cli\"
path = \"src/bin/extra_cli.rs\"
";
  let vfs = RepoVfs::from_utf8_memory([
    (
      "tarski.toml",
      "[general]\nagents_md_hard_max_bytes = 22000\nagents_md_path = \"AGENTS.md\"\nagents_md_soft_max_bytes = 15000\nbaseline_path = \"tarski_waivers.toml\"\nmax_directory_stems = 12\nmax_doc_fence_columns = 100\nproject_manifest_path = \"project.toml\"\n",
    ),
    ("project.toml", project_toml),
    ("Cargo.toml", cargo_toml),
    ("src/main.rs", "fn main() {}\n"),
    ("src/bin/extra_cli.rs", "fn main() {}\n"),
    ("src/bin/nested_cli/main.rs", "fn main() {}\n"),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();

  let mut diags = Vec::new();
  check_manifest_freshness(&vfs, &cfg, &file_set, &mut diags).unwrap();
  assert!(
    diags.is_empty(),
    "implicit Cargo main.rs and src/bin/<name>/main.rs names must resolve: {diags:?}"
  );

  let claimed_stem_project = "\
[launcher]
backend_bin = \"extra_cli\"

[release]
binary_name = \"renamed_cli\"
";
  let claimed_vfs = vfs.with_overlay("project.toml", claimed_stem_project.as_bytes().to_vec());
  let claimed_cfg = load_config_from_vfs(&claimed_vfs).unwrap();
  let mut claimed_diags = Vec::new();
  check_manifest_freshness(&claimed_vfs, &claimed_cfg, &file_set, &mut claimed_diags).unwrap();
  assert_eq!(
    claimed_diags.len(),
    1,
    "claimed src/bin/extra_cli.rs must not infer extra_cli: {claimed_diags:?}"
  );
  assert!(claimed_diags[0].message.contains("extra_cli"), "{claimed_diags:?}");

  let disabled_cargo = "\
[package]
name = \"root_app\"
version = \"0.1.0\"
autobins = false
";
  let disabled = vfs.with_overlay("Cargo.toml", disabled_cargo.as_bytes().to_vec());
  let mut disabled_diags = Vec::new();
  check_manifest_freshness(&disabled, &cfg, &file_set, &mut disabled_diags).unwrap();
  assert_eq!(
    disabled_diags.len(),
    2,
    "autobins = false must reject implicit bins: {disabled_diags:?}"
  );
}

#[test]
fn flags_dangling_release_trigger_targets_even_when_no_targets_are_declared() {
  let project_toml = "\
[release]
trigger_targets = [\"ghost-release\"]

[release.pages]
trigger_targets = [\"ghost-pages\"]

[[release.subprojects]]
id = \"sub\"
trigger_targets = [\"ghost-sub\"]
";
  let vfs = RepoVfs::from_utf8_memory([
    (
      "tarski.toml",
      "[general]\nagents_md_hard_max_bytes = 22000\nagents_md_path = \"AGENTS.md\"\nagents_md_soft_max_bytes = 15000\nbaseline_path = \"tarski_waivers.toml\"\nmax_directory_stems = 12\nmax_doc_fence_columns = 100\nproject_manifest_path = \"project.toml\"\n",
    ),
    ("project.toml", project_toml),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();
  let mut diags = Vec::new();
  check_manifest_freshness(&vfs, &cfg, &file_set, &mut diags).unwrap();
  assert_eq!(
    diags.len(),
    3,
    "dangling trigger_targets must fail even with zero [[targets]]: {diags:?}"
  );
  assert!(diags.iter().all(|d| d.rule == "stale-manifest-path" && d.span.is_some()));
}

#[test]
fn detects_stale_shell_entrypoints_covered_by_suite_dirs_and_parent_tests_via_check_vfs() {
  let project_toml = "\
[topology]
shell_entrypoints = [
  \"crates/core/src/engine.rs\",
  \"crates/core/src/simd/avx.rs\",
]
";
  let vfs = RepoVfs::from_utf8_memory([
    (
      "tarski.toml",
      "[general]\nagents_md_hard_max_bytes = 22000\nagents_md_path = \"AGENTS.md\"\nagents_md_soft_max_bytes = 15000\nbaseline_path = \"tarski_waivers.toml\"\nmax_directory_stems = 12\nmax_doc_fence_columns = 100\nproject_manifest_path = \"project.toml\"\n",
    ),
    ("project.toml", project_toml),
    ("crates/core/src/engine.rs", "pub fn run() -> u32 {\n  1\n}\n"),
    ("crates/core/src/engine_test/cases_test.rs", "#[test]\nfn run_ok() {}\n"),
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

#[test]
fn handles_ts_test_suppression_comment_and_python_test_report_any() {
  let tarski = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"tarski_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"project.toml\"

[framework_topology]
allowed_suppression_paths = [\"tools/decode_test.py\"]
";
  let project = "\
[topology]
allowed_suppression_paths = [\"web-ui/src/cast_test.ts\", \"web-ui/src/double_only_test.ts\"]
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", tarski),
    ("project.toml", project),
    (
      "tools/decode_test.py",
      "def test_dec(x: object) -> object:\n  return x  # pyright: ignore[reportAny]\n",
    ),
    (
      "web-ui/src/cast_test.ts",
      "// oxlint-disable-next-line typescript/no-unsafe-type-assertion -- test boundary\nexport const v = 1 as unknown as string;\n",
    ),
    ("web-ui/src/double_only_test.ts", "export const v = 1 as unknown as string;\n"),
  ]);
  let cfg = load_config_from_vfs(&vfs).unwrap();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();
  let mut diags = Vec::new();
  check_manifest_freshness(&vfs, &cfg, &file_set, &mut diags).unwrap();
  assert_eq!(diags.len(), 1, "only double_only_test.ts should be stale: {diags:?}");
  assert_eq!(diags[0].rule, "stale-suppression-exemption");
  assert!(diags[0].message.contains("double_only_test.ts"), "{diags:?}");
}

#[test]
fn flags_overlapping_review_specialists_and_allows_excluded_disjoint_sets() {
  let tarski = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"tarski_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"project.toml\"
";
  let disjoint_project = "\
[[review.specialists]]
exclude_patterns = [\"**/tsconfig.json\"]
id = \"runtime\"
patterns = [\"ui/**\"]

[[review.specialists]]
id = \"build\"
patterns = [\"ui/**/tsconfig.json\"]
";
  let overlapping_project = "\
[[review.specialists]]
id = \"runtime\"
patterns = [\"ui/**\"]

[[review.specialists]]
id = \"build\"
patterns = [\"ui/tsconfig.json\"]
";
  let base_vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", tarski),
    ("project.toml", disjoint_project),
    ("ui/app.ts", "export const x = 1;\n"),
    ("ui/tsconfig.json", "{}\n"),
  ]);
  let disjoint_diags: Vec<_> = crate::check_vfs(&base_vfs)
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "review-specialist-overlap")
    .collect();
  assert!(disjoint_diags.is_empty(), "{disjoint_diags:?}");

  let overlap_vfs = base_vfs.with_overlay("project.toml", overlapping_project.as_bytes().to_vec());
  let cfg = load_config_from_vfs(&overlap_vfs).unwrap();
  let vfs_diags: Vec<_> = crate::check_vfs(&overlap_vfs)
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "review-specialist-overlap")
    .collect();
  assert_eq!(vfs_diags.len(), 1, "{vfs_diags:?}");
  assert_eq!(vfs_diags[0].file, "project.toml");
  assert!(vfs_diags[0].span.is_some());
  assert!(vfs_diags[0].message.contains("'build' overlaps 'runtime' on 'ui/tsconfig.json'"));

  let file_diags: Vec<_> = crate::check_file(&overlap_vfs, &cfg, "project.toml")
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "review-specialist-overlap")
    .collect();
  assert_eq!(file_diags, vfs_diags);
}

#[test]
fn flags_knip_contract_and_prod_flag_drift_with_check_file_parity() {
  let valid_knip = "\
{
  \"ignoreExportsUsedInFile\": true,
  \"workspaces\": {
    \"web-ui\": {
      \"entry\": [\"src/live_shell.ts!\", \"./src/protocol_api.ts!\", \"!src/excluded_api.ts!\"]
    }
  }
}
";
  let valid_vfs =
    RepoVfs::from_utf8_memory(live_repo_entries()).with_overlay("knip.json", valid_knip.into());
  let valid_cfg = load_config_from_vfs(&valid_vfs).unwrap();
  let valid_diags: Vec<_> = crate::check_vfs(&valid_vfs)
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "knip-contract-parity")
    .collect();
  assert!(valid_diags.is_empty(), "{valid_diags:?}");
  let valid_file_diags: Vec<_> = crate::check_file(&valid_vfs, &valid_cfg, "knip.json")
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "knip-contract-parity")
    .collect();
  assert!(valid_file_diags.is_empty(), "{valid_file_diags:?}");

  let bad_knip = "\
{
  \"ignoreExportsUsedInFile\": false,
  \"workspaces\": {
    \"web-ui\": {
      \"entry\": [\"src/live_shell.ts!\", \"src/protocol_api.ts!\", \"src/stale_api.ts!\"]
    }
  }
}
";
  let bad_vfs = valid_vfs.with_overlay("knip.json", bad_knip.into());
  let bad_cfg = load_config_from_vfs(&bad_vfs).unwrap();
  let vfs_diags: Vec<_> = crate::check_vfs(&bad_vfs)
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "knip-contract-parity")
    .collect();
  assert_eq!(vfs_diags.len(), 2, "{vfs_diags:?}");
  assert!(vfs_diags.iter().all(|d| d.file == "knip.json" && d.span.is_some()));

  let stale_diag = vfs_diags
    .iter()
    .find(|d| d.message.contains("web-ui/src/stale_api.ts"))
    .expect("stale api diag");
  let sp = stale_diag.span.expect("span");
  assert_eq!(&bad_knip[sp.start()..sp.end()], "\"src/stale_api.ts!\"");

  let flag_diag = vfs_diags
    .iter()
    .find(|d| d.message.contains("ignoreExportsUsedInFile"))
    .expect("ignoreExportsUsedInFile diag");
  let flag_sp = flag_diag.span.expect("span");
  assert_eq!(&bad_knip[flag_sp.start()..flag_sp.end()], "\"ignoreExportsUsedInFile\"");

  let file_diags: Vec<_> = crate::check_file(&bad_vfs, &bad_cfg, "knip.json")
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "knip-contract-parity")
    .collect();
  assert_eq!(file_diags, vfs_diags);
}

#[test]
fn flags_knip_prod_project_test_exclusion_leaks_with_check_file_parity() {
  let base_vfs = RepoVfs::from_utf8_memory(live_repo_entries());
  for (leaky_knip, expected_span) in [
    (
      "{\n  \"ignoreExportsUsedInFile\": true,\n  \"workspaces\": {\n    \"web-ui\": {\n      \"entry\": [\"src/live_shell.ts!\", \"src/**/*_test.ts\"],\n      \"project\": [\"src/**/*.ts!\", \"!src/**/*_test.ts!\"]\n    }\n  }\n}\n",
      "\"src/**/*.ts!\"",
    ),
    (
      "{\n  \"ignoreExportsUsedInFile\": true,\n  \"workspaces\": {\n    \"web-ui\": {\n      \"entry\": [\"src/live_shell.ts!\", \"src/**/*_test.ts\"],\n      \"project\": [\"src/**/*.ts!\", \"!src/**/*_test.ts!\", \"!src/**/*_test/**!\", \"!src/**/testing/**\"]\n    }\n  }\n}\n",
      "\"src/**/*.ts!\"",
    ),
    (
      "{\n  \"ignoreExportsUsedInFile\": true,\n  \"workspaces\": {\n    \"web-ui\": {\n      \"entry\": [\"src/live_shell.ts!\"],\n      \"project\": [\"./**/*.ts!\", \"!src/**/*_test.ts!\", \"!src/**/*_test/**!\", \"!src/**/testing/**!\"]\n    }\n  }\n}\n",
      "\"./**/*.ts!\"",
    ),
  ] {
    let vfs = base_vfs.with_overlay("knip.json", leaky_knip.into());
    let cfg = load_config_from_vfs(&vfs).unwrap();
    let leaky_diags: Vec<_> = crate::check_vfs(&vfs)
      .unwrap()
      .into_iter()
      .filter(|d| d.file == "knip.json" && d.rule == "prod-test-exclusion")
      .collect();
    assert_eq!(leaky_diags.len(), 1, "{leaky_diags:?}");
    let leak_sp = leaky_diags[0].span.expect("span");
    assert_eq!(&leaky_knip[leak_sp.start()..leak_sp.end()], expected_span);
    let leaky_file_diags: Vec<_> = crate::check_file(&vfs, &cfg, "knip.json")
      .unwrap()
      .into_iter()
      .filter(|d| d.rule == "prod-test-exclusion")
      .collect();
    assert_eq!(leaky_file_diags, leaky_diags);
  }
  let flat_ok = "{\n  \"ignoreExportsUsedInFile\": true,\n  \"workspaces\": {\n    \"web-ui\": {\n      \"entry\": [\"src/live_shell.ts!\"],\n      \"project\": [\"*.ts!\", \"!*_test.ts!\"]\n    }\n  }\n}\n";
  let ok_vfs = base_vfs.with_overlay("knip.json", flat_ok.into());
  let ok_cfg = load_config_from_vfs(&ok_vfs).unwrap();
  assert!(
    !crate::check_file(&ok_vfs, &ok_cfg, "knip.json")
      .unwrap()
      .iter()
      .any(|d| d.rule == "prod-test-exclusion")
  );
}
