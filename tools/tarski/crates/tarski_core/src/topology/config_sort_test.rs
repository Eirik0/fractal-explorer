use std::collections::{BTreeMap, BTreeSet};

use super::super::cspell::check_cspell_and_dictionaries;
use super::check_config_sorting;
use crate::config::{GeneralConfig, TarskiConfig};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;
use crate::{CheckDomain, fix_vfs_domains};

const VALID_CONFIG_ARCHIVE: &str = r#"
-- Cargo.toml --
[workspace.lints.clippy]
all = { level = "warn", priority = -1 }
pedantic = { level = "warn", priority = -1 }

allow_attributes = "warn"
unwrap_used = "warn"

[workspace.lints.rust]
rust_2018_idioms = { level = "warn", priority = -1 }

let_underscore_drop = "warn"
unsafe_code = "deny"
-- .clippy.toml --
[[disallowed-methods]]
path = "f32::mul_add"
reason = "no libm"

[[disallowed-methods]]
path = "f64::mul_add"
reason = "no libm"

[[disallowed-types]]
path = "std::collections::HashMap"
reason = "deterministic"
-- .oxlintrc.json --
{
  "rules": {
    "eslint/arrow-body-style": "error",
    "unicorn/no-null": "error"
  },
  "overrides": [
    {
      "files": ["**/*.ts"],
      "rules": {
        "project/class-encapsulation": "error",
        "project/identifier-case": "error"
      }
    }
  ]
}
-- tarski.toml --
[[thresholds]]
file = ".clippy.toml"
format = "toml"
keys = ["cognitive-complexity-threshold", "too-many-lines-threshold"]

[[thresholds]]
file = ".rustfmt.toml"
format = "toml"
keys = ["comment_width", "max_width"]
-- project.toml --
[topology]
checked_dir_roots = ["crates", "web-ui/src"]

[topology.s1_crate_allowed_deps]
app_server = ["axum", "tokio"]

[[targets]]
id = "zeta-s0"
paths = ["tools/**"]
stratum = "s0"

[[targets]]
id = "alpha-s1"
paths = ["crates/**"]
stratum = "s1"
-- tools/dictionaries/math.txt --
bailout
dyadic
-- tools/dictionaries/tooling.txt --
nextest
tombi
"#;

const BAD_CONFIG_ARCHIVE: &str = r#"
-- Cargo.toml --
[workspace.lints.clippy]
pedantic = { level = "warn", priority = -1 }
all = { level = "warn", priority = -1 }
unwrap_used = "warn"
allow_attributes = "warn"

[workspace.lints.rust]
let_underscore_drop = "warn"
rust_2018_idioms = { level = "warn", priority = -1 }
-- .clippy.toml --
[[disallowed-methods]]
path = "f64::mul_add"
reason = "no libm"

[[disallowed-methods]]
path = "f32::mul_add"
reason = "no libm"
-- .oxlintrc.json --
{
  // JSONC comment with multi-byte UTF-8 em-dash — must preserve exact line offsets
  "rules": {
    "unicorn/no-null": "error",
    /* block comment before unsorted rule */
    "eslint/eqeqeq": "error"
  },
  "overrides": [
    {
      "files": ["**/*.ts"],
      "rules": {
        "project/identifier-case": "error",
        "project/class-encapsulation": "error"
      }
    }
  ]
}
-- tarski.toml --
[[thresholds]]
file = ".rustfmt.toml"
format = "toml"
keys = ["max_width", "comment_width"]

[[thresholds]]
file = ".clippy.toml"
format = "toml"
keys = ["cognitive-complexity-threshold"]
-- project.toml --
[topology]
checked_dir_roots = ["web-ui/src", "crates"]

[topology.s1_crate_allowed_deps]
app_server = ["tokio", "axum"]
-- tools/dictionaries/math.txt --
dyadic
bailout
-- tools/dictionaries/tooling.txt --
dyadic
tombi
tombi
"#;

#[test]
fn enforces_sorted_cargo_lints_clippy_oxlint_thresholds_and_topology_while_allowing_dag_targets() {
  let config = TarskiConfig {
    general: GeneralConfig {
      project_manifest_path: RepoPath::new("project.toml"),
      ..GeneralConfig::default()
    },
    ..TarskiConfig::default()
  };

  let ok_diagnostics = run_archive_sort_check(VALID_CONFIG_ARCHIVE, &config);
  assert!(ok_diagnostics.is_empty(), "expected clean config sorting: {ok_diagnostics:?}");

  let bad_diagnostics = run_archive_sort_check(BAD_CONFIG_ARCHIVE, &config);
  assert_eq!(bad_diagnostics.len(), 14, "{bad_diagnostics:?}");
  assert!(bad_diagnostics.iter().all(|d| d.rule == "config-sorted"));
  let eq_diagnostic = bad_diagnostics
    .iter()
    .find(|d| d.file.as_str() == ".oxlintrc.json" && d.message.contains("eslint/eqeqeq"))
    .expect("eslint/eqeqeq diagnostic");
  assert_eq!(
    eq_diagnostic.line, 6,
    "JSONC comments must preserve exact raw line offsets: {eq_diagnostic:?}"
  );
}

#[test]
fn fix_vfs_domains_converges_all_config_targets_and_leaves_only_cross_dictionary_duplicate() {
  let config = TarskiConfig {
    general: GeneralConfig {
      project_manifest_path: RepoPath::new("project.toml"),
      ..GeneralConfig::default()
    },
    ..TarskiConfig::default()
  };
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(BAD_CONFIG_ARCHIVE));
  let waivers = BTreeMap::new();
  let domains = BTreeSet::from([CheckDomain::Topology]);

  let report = fix_vfs_domains(&vfs, &config, &domains, &waivers).unwrap();
  assert!(report.passes >= 2, "expected multi-pass thresholds+keys convergence: {report:?}");

  let remaining_sort: Vec<_> =
    report.remaining_diagnostics.iter().filter(|d| d.rule == "config-sorted").collect();
  assert_eq!(
    remaining_sort.len(),
    2,
    "expected symmetric cross-dict duplicates left: {remaining_sort:?}"
  );
  assert!(remaining_sort.iter().any(|d| d.file.as_str() == "tools/dictionaries/math.txt"
    && d.message.contains("also declared in `tools/dictionaries/tooling.txt`")
    && d.edits.is_empty()));
  assert!(remaining_sort.iter().any(|d| d.file.as_str() == "tools/dictionaries/tooling.txt"
    && d.message.contains("also declared in `tools/dictionaries/math.txt`")
    && d.edits.is_empty()));

  let oxlint_fixed = report.updated_files.get(".oxlintrc.json").unwrap();
  assert!(
    oxlint_fixed
      .contains("/* block comment before unsorted rule */\n    \"eslint/eqeqeq\": \"error\","),
    "JSONC block comment and normalized trailing comma must survive:\n{oxlint_fixed}"
  );

  let mut converged_vfs = vfs;
  for (path, text) in &report.updated_files {
    converged_vfs = converged_vfs.with_overlay(path, text.as_bytes().to_vec());
  }
  let second_pass = fix_vfs_domains(&converged_vfs, &config, &domains, &waivers).unwrap();
  assert!(second_pass.updated_files.is_empty(), "config-sorted fix must be idempotent");
}

#[test]
fn sorts_and_auto_fixes_tarski_naming_and_project_scoped_naming_tables() {
  let archive = r#"
-- tarski.toml --
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = "AGENTS.md"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
project_manifest_path = "project.toml"
waivers_path = "tarski_waivers.toml"

[naming]
allowed_compounds = ["tmp_path", "cfg_test"]

[naming.banned_subwords]
ws = ["workspace", "websocket", "whitespace"]
buf = "buffer"
-- project.toml --
[[naming.scoped]]
banned_subwords = { dirs = "directions", dir = "direction" }
exclude_paths = ["z.ts", "a.ts"]
paths = ["ui/**", "crates/**"]
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let config = crate::config::load_config_from_vfs(&vfs).unwrap();
  let domains = BTreeSet::from([CheckDomain::Topology]);
  let report = fix_vfs_domains(&vfs, &config, &domains, &BTreeMap::new()).unwrap();

  let fixed_tarski = report.updated_files.get("tarski.toml").unwrap();
  assert!(
    fixed_tarski.contains("allowed_compounds = [\"cfg_test\", \"tmp_path\"]"),
    "{fixed_tarski}"
  );
  assert!(
    fixed_tarski.contains(concat!(
      "buf = \"buffer\"\n",
      "ws = [\"websocket\", \"whitespace\", \"workspace\"]"
    )),
    "{fixed_tarski}"
  );

  let fixed_project = report.updated_files.get("project.toml").unwrap();
  assert!(
    fixed_project.contains("banned_subwords = { dir = \"direction\", dirs = \"directions\" }"),
    "{fixed_project}"
  );
  assert!(fixed_project.contains("exclude_paths = [\"a.ts\", \"z.ts\"]"), "{fixed_project}");
  assert!(fixed_project.contains("paths = [\"crates/**\", \"ui/**\"]"), "{fixed_project}");
}

#[test]
fn sorts_and_auto_fixes_multiple_project_scoped_naming_sub_tables() {
  let archive = r#"
-- tarski.toml --
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = "AGENTS.md"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
project_manifest_path = "project.toml"
waivers_path = "tarski_waivers.toml"
-- project.toml --
[[naming.scoped]]
paths = ["crates/a/**"]

[naming.scoped.banned_subwords]
ws = ["workspace", "websocket"]
dir = "direction"

[[naming.scoped]]
paths = ["crates/b/**"]

[naming.scoped.banned_subwords]
tmp = "temp"
buf = ["scratch", "buffer"]
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let config = crate::config::load_config_from_vfs(&vfs).unwrap();
  let domains = BTreeSet::from([CheckDomain::Topology]);
  let report = fix_vfs_domains(&vfs, &config, &domains, &BTreeMap::new()).unwrap();

  let fixed_project = report.updated_files.get("project.toml").expect("updated project.toml");
  assert!(
    fixed_project.contains(concat!("dir = \"direction\"\n", "ws = [\"websocket\", \"workspace\"]")),
    "{fixed_project}"
  );
  assert!(
    fixed_project.contains("buf = [\"buffer\", \"scratch\"]\ntmp = \"temp\""),
    "{fixed_project}"
  );
  assert!(
    report.remaining_diagnostics.iter().all(|d| d.rule != "config-sorted"),
    "expected zero remaining config-sorted diagnostics: {:?}",
    report.remaining_diagnostics
  );
}

const CONTRACTS_SORT_ARCHIVE: &str = r#"
-- tarski.toml --
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = "AGENTS.md"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
project_manifest_path = "project.toml"
waivers_path = "tarski_waivers.toml"
-- project.toml --
[build]
alpha = 1
zeta = 2

[[contracts]]
constants = ["Z_CONST", "A_CONST"]
manifest_constants = { Z_KEY = "build.zeta", A_KEY = "build.alpha" }
output = "ui/a_api.ts"
sources = ["crates/b.rs", "crates/a.rs"]
types = ["ZType", "AType"]

[[contracts]]
constants = ["A_ONLY"]
output = "ui/b_api.ts"
sources = ["crates/a.rs"]
types = []

[contracts.manifest_constants]
A_SUB = "build.alpha"
Z_SUB = "build.zeta"

[[contracts]]
constants = []
output = "ui/c_api.ts"
sources = ["crates/a.rs"]
types = []

[contracts.manifest_constants]
Z_SECOND = "build.zeta"
A_SECOND = "build.alpha"
"#;

#[test]
fn sorts_and_auto_fixes_project_contracts_arrays_and_manifest_constants_with_check_file_parity() {
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(CONTRACTS_SORT_ARCHIVE));
  let config = crate::config::load_config_from_vfs(&vfs).unwrap();
  let project_path = RepoPath::new("project.toml");

  let mut batch_diagnostics = Vec::new();
  check_config_sorting(&vfs, &config, &mut batch_diagnostics).expect("batch contracts sort");
  let mut file_diagnostics = Vec::new();
  super::check_config_sorting_file(&vfs, &config, &project_path, &mut file_diagnostics)
    .expect("file contracts sort");
  assert_eq!(file_diagnostics, batch_diagnostics);

  assert_eq!(batch_diagnostics.len(), 5, "{batch_diagnostics:?}");
  let project_source = vfs.read_utf8(&project_path).unwrap();
  for (expected, snippet) in [
    ("[[contracts]] (0) constants", "\"A_CONST\""),
    ("[[contracts]] (0) sources", "\"crates/a.rs\""),
    ("[[contracts]] (0) types", "\"AType\""),
    ("[[contracts]] (0) manifest_constants", "A_KEY"),
    ("[[contracts]] (2) manifest_constants", "A_SECOND"),
  ] {
    let diagnostic = batch_diagnostics
      .iter()
      .find(|d| d.message.contains(expected))
      .unwrap_or_else(|| panic!("missing diagnostic for {expected}: {batch_diagnostics:?}"));
    let span = diagnostic.span.expect("exact diagnostic span");
    assert_eq!(&project_source[span.start()..span.end()], snippet, "wrong span for {expected}");
    assert!(diagnostic.line > 1, "expected multi-line offset for {expected}: {diagnostic:?}");
  }
  assert!(
    batch_diagnostics.iter().all(|d| !d.message.contains("[[contracts]] (1)")),
    "sorted contract (1) must not emit diagnostics: {batch_diagnostics:?}"
  );

  let domains = BTreeSet::from([CheckDomain::Topology]);
  let report = fix_vfs_domains(&vfs, &config, &domains, &BTreeMap::new()).unwrap();
  let fixed_project = report.updated_files.get("project.toml").expect("updated project.toml");
  assert!(fixed_project.contains("constants = [\"A_CONST\", \"Z_CONST\"]"), "{fixed_project}");
  assert!(
    fixed_project.contains("sources = [\"crates/a.rs\", \"crates/b.rs\"]"),
    "{fixed_project}"
  );
  assert!(fixed_project.contains("types = [\"AType\", \"ZType\"]"), "{fixed_project}");
  assert!(
    fixed_project
      .contains("manifest_constants = { A_KEY = \"build.alpha\", Z_KEY = \"build.zeta\" }"),
    "{fixed_project}"
  );
  assert!(
    fixed_project.contains("A_SECOND = \"build.alpha\"\nZ_SECOND = \"build.zeta\""),
    "{fixed_project}"
  );
  assert!(
    report.remaining_diagnostics.iter().all(|d| d.rule != "config-sorted"),
    "expected zero remaining config-sorted diagnostics: {:?}",
    report.remaining_diagnostics
  );
}

#[test]
fn config_sorted_allows_equal_adjacent_entries_and_resolves_fallback_literal_lines() {
  let tarski_raw = "\
[[thresholds]]
file = \".clippy.toml\"
format = \"toml\"
keys = [\"alpha\", \"alpha\"]

[[thresholds]]
file = \".clippy.toml\"
format = \"toml\"
keys = [\"beta\"]
";
  let project_raw = "\
# Line 1 comment
# Line 2 comment
topology.checked_dir_roots = [\"z-dir\", \"a-dir\"]
";
  let vfs = RepoVfs::from_utf8_memory([("tarski.toml", tarski_raw), ("project.toml", project_raw)]);
  let config = TarskiConfig {
    general: GeneralConfig {
      project_manifest_path: RepoPath::new("project.toml"),
      ..GeneralConfig::default()
    },
    ..TarskiConfig::default()
  };
  let mut diagnostics = Vec::new();
  check_config_sorting(&vfs, &config, &mut diagnostics).expect("sort check");

  assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
  assert_eq!(diagnostics[0].file.as_str(), "project.toml");
  assert_eq!(diagnostics[0].line, 3);
  assert_eq!(diagnostics[0].span, None);
}

#[test]
fn flags_duplicate_oxlintrc_keys_and_suppresses_sort_edits_with_check_file_parity() {
  let raw_oxlintrc = r#"{
  "rules": {
    "z-rule": "error",
    "a-rule": "warn",
    "a-rule": "error"
  },
  "overrides": []
}
"#;
  let vfs = RepoVfs::from_utf8_memory([(".oxlintrc.json", raw_oxlintrc)]);
  let path = RepoPath::new(".oxlintrc.json");
  let config = TarskiConfig::default();

  let mut batch_diagnostics = Vec::new();
  check_config_sorting(&vfs, &config, &mut batch_diagnostics).expect("batch oxlintrc");
  let mut file_diagnostics = Vec::new();
  super::check_config_sorting_file(&vfs, &config, &path, &mut file_diagnostics)
    .expect("file oxlintrc");

  assert_eq!(file_diagnostics, batch_diagnostics);
  let duplicate = batch_diagnostics
    .iter()
    .find(|d| d.rule == "config-sorted" && d.message.contains("Duplicate JSONC key 'a-rule'"))
    .unwrap_or_else(|| panic!("expected duplicate key diagnostic: {batch_diagnostics:?}"));
  let duplicate_span = duplicate.span.expect("duplicate key span");
  assert_eq!(&raw_oxlintrc[duplicate_span.start()..duplicate_span.end()], "\"a-rule\"");
  assert!(
    batch_diagnostics.iter().all(|d| d.edits.is_empty()),
    "duplicate keys must suppress sort TextEdits: {batch_diagnostics:?}"
  );
}

fn run_archive_sort_check(archive: &str, config: &TarskiConfig) -> Vec<Diagnostic> {
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let mut diagnostics = Vec::new();
  check_config_sorting(&vfs, config, &mut diagnostics).expect("sort check");
  check_cspell_and_dictionaries(&vfs, &mut diagnostics).expect("cspell check");
  diagnostics
}
