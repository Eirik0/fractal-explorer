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

fn run_archive_sort_check(archive: &str, config: &TarskiConfig) -> Vec<Diagnostic> {
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let mut diagnostics = Vec::new();
  check_config_sorting(&vfs, config, &mut diagnostics).expect("sort check");
  check_cspell_and_dictionaries(&vfs, &mut diagnostics).expect("cspell check");
  diagnostics
}
