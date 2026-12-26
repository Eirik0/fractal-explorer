use std::collections::BTreeSet;

use super::{check_language_file, check_languages_for_domains};
use crate::CheckDomain;
use crate::config::{GeneralConfig, Stratum, TargetSpec, TarskiConfig, TopologyConfig};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::rules::proofs::gfm_heading_slugs;
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

fn check_all_languages(
  vfs: &RepoVfs,
  config: &TarskiConfig,
) -> Result<Vec<Diagnostic>, TarskiError> {
  check_languages_for_domains(vfs, config, &CheckDomain::all_set())
}

#[test]
fn verifies_doc_fence_widths_and_proof_ref_anchors() {
  let archive = r#"
-- docs/proofs/math_01_ieee754_and_kernels.md --
# Proofs

## NaN-Safe Escape-Time Bailout Polarities

**Symbols:** `valid` in `crates/core/src/lib.rs`.

Valid proof paragraph.

```rust
let too_wide = "012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789";
```
-- AGENTS.md --
Valid template `proof-ref: math_01#<slug>` and broken `proof-ref: math_01#stale-in-agents`.
-- crates/core/src/lib.rs --
//! Meta mention `proof-ref:` in prose is allowed.
// proof-ref: math_01#nan-safe-escape-time-bailout-polarities
// proof-ref: math_01#missing-theorem
// proof-ref: math_01#...
// Wrapped citation fails closed: proof-ref:
pub fn valid() {}
"#;
  let files = parse_txtar(archive);
  let slugs =
    gfm_heading_slugs(files.get("docs/proofs/math_01_ieee754_and_kernels.md").expect("md"));
  assert!(slugs.contains("nan-safe-escape-time-bailout-polarities"));
  let vfs = RepoVfs::from_utf8_memory(files);

  let mut config = sample_config();
  config.general.max_doc_fence_columns = 80;
  let diagnostics = check_all_languages(&vfs, &config).expect("languages");
  let rules: BTreeSet<&str> = diagnostics.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("md-fence-width"));
  assert!(rules.contains("proof-ref-anchor"));
  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "proof-ref-anchor").count(),
    4,
    "{diagnostics:?}"
  );
  assert_eq!(diagnostics.len(), 5, "{diagnostics:?}");
}

#[test]
fn flags_inline_tests_test_prefixes_non_hermetic_imports_tuples_and_suppressions() {
  let archive = r#"
-- crates/lib_a/src/lib.rs --
// ======== Banner ========
// TODO: remove banner
#[cfg(test)]
mod tests {
  use std::net::TcpListener;
  use tokio::time::sleep;
  use tokio::time;
  #[test]
  fn test_bad_prefix() {
    let _ = TcpListener::bind("127.0.0.1:0");
    let _ = sleep;
    let _ = time::sleep;
  }
}
-- web-ui/src/helper.ts --
// @ts-nocheck
// oxlint-disable-next-line typescript/no-unsafe-type-assertion -- unauthorized path
export function pairCoords(raw: unknown): readonly [number, number] {
  const arrowPair = (): [string, string] => ["a", "b"];
  void arrowPair;
  return (raw as unknown as [number, number]);
}
-- web-ui/src/worker/worker_transport.ts --
// oxlint-disable
// oxlint-disable-next-line typescript/no-unsafe-type-assertion
// oxlint-disable-next-line typescript/no-unsafe-type-assertion, typescript/no-explicit-any -- multi
/* oxlint-disable-next-line typescript/no-unsafe-type-assertion -- block comment */
export function decodeTransport(raw: unknown): number {
  // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- boundary narrowing
  return raw as number;
}
-- crates/lib_a/src/broken.rs --
pub fn unclosed( {
-- web-ui/src/broken.ts --
export const missingValue = ;
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let diagnostics = check_all_languages(&vfs, &sample_config()).expect("language check");
  let rules: BTreeSet<&str> = diagnostics.iter().map(|d| d.rule.as_str()).collect();

  assert!(rules.contains("comment-hygiene"));
  assert!(rules.contains("rust-no-inline-tests"));
  assert!(rules.contains("rust-test-name-prefix"));
  assert!(rules.contains("rust-hermetic-test"));
  assert!(rules.contains("no-suppression"));
  assert!(rules.contains("ts-no-homogeneous-tuple"));
  assert!(rules.contains("rust-syntax-error"));
  assert!(rules.contains("ts-syntax-error"));
  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "ts-no-homogeneous-tuple").count(),
    2,
    "expected both export function and arrow helper tuple returns to fire: {diagnostics:?}"
  );
  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "no-suppression").count(),
    7,
    "expected @ts-nocheck, unauthorized helper directive, helper cast, and 4 malformed worker_transport directives to fire while valid boundary directive passes: {diagnostics:?}"
  );
  assert!(
    diagnostics.iter().filter(|d| d.rule == "rust-hermetic-test").count() >= 3,
    "expected std::net, use tokio::time::sleep, and time::sleep to fire: {diagnostics:?}"
  );
}

#[test]
fn flags_cfg_test_hooks_in_s1_library_crates_while_allowing_host_packages() {
  let archive = r#"
-- crates/lib_a/src/hooked.rs --
pub struct Model(u32);

impl Model {
  #[cfg(test)]
  pub fn seeded_for_test() -> Self {
    Self(1)
  }
}

#[cfg(test)]
fn free_hook_for_test() -> u32 {
  2
}

#[cfg(test)]
#[path = "hooked_test.rs"]
mod tests;
-- crates/app_server/src/auth.rs --
pub struct HostAuth;

impl HostAuth {
  #[cfg(test)]
  pub(crate) fn new_for_test() -> Self {
    Self
  }
}

#[cfg(test)]
#[path = "auth_test.rs"]
mod tests;
-- crates/app_server/src/auth_test.rs --
use std::net::TcpListener;

#[test]
fn host_package_test_may_bind_loopback() {
  drop(TcpListener::bind("127.0.0.1:0"));
}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let diagnostics = check_all_languages(&vfs, &sample_config()).expect("language check");
  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "rust-no-library-test-hooks").count(),
    2,
    "expected S1 library impl hook and free fn hook to fire while host_packages hook passes: {diagnostics:?}"
  );
  assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
}

const CARGO_LINKAGE_ARCHIVE: &str = r#"
-- crates/my-demo/Cargo.toml --
[package]
name = "my-demo"
version = "0.1.0"
edition = "2024"

[dependencies]
base-dep = "1"

[target.'cfg(target_arch = "wasm32")'.dependencies]
wasm-bindgen = "0.2"

[target.'cfg(unix)'.dev-dependencies]
unix-dev = "0.1"

[target.'cfg(windows)'.build-dependencies]
win-build = "0.1"
-- crates/my-demo/src/lib.rs --
use base_dep::Item;
use wasm_bindgen::JsValue;

pub fn api() {
  let _ = (Item, JsValue);
}
-- crates/my-demo/src/helper.rs --
use my_demo::api;

pub fn call_self() {
  api();
}
-- crates/my-demo/src/main.rs --
use my_demo::api;

fn main() {
  api();
}
-- crates/my-demo/examples/demo.rs --
use my_demo::api;
use unix_dev::Helper;
use win_build::Tool;

fn main() {
  let _ = (Helper, Tool);
  api();
}
-- crates/my-demo/benches/perf.rs --
use my_demo::api;

fn main() {
  api();
}
-- crates/my-demo/src/bin/cli.rs --
use my_demo::api;

fn main() {
  api();
}
-- crates/custom-pkg/Cargo.toml --
[package]
name = "custom-pkg"
version = "0.1.0"
edition = "2024"

[lib]
name = "renamed-core"
-- crates/custom-pkg/src/lib.rs --
pub fn core_api() {}
-- crates/custom-pkg/examples/use_lib_name.rs --
use renamed_core::core_api;

fn main() {
  core_api();
}
-- crates/custom-pkg/examples/wrong_pkg_name.rs --
use custom_pkg::core_api;

fn main() {
  core_api();
}
-- crates/bin-only/Cargo.toml --
[package]
name = "bin-only"
version = "0.1.0"
edition = "2024"
-- crates/bin-only/src/main.rs --
fn main() {}
-- crates/bin-only/src/bin/extra.rs --
use bin_only::missing;

fn main() {
  missing();
}
"#;

#[test]
fn resolves_target_config_deps_and_own_lib_linkage_for_cli_and_check_language_file() {
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(CARGO_LINKAGE_ARCHIVE));
  let config = sample_config();

  let all_diagnostics = check_all_languages(&vfs, &config).expect("languages");
  let checked_files = [
    "crates/my-demo/src/lib.rs",
    "crates/my-demo/src/main.rs",
    "crates/my-demo/src/helper.rs",
    "crates/my-demo/examples/demo.rs",
    "crates/my-demo/benches/perf.rs",
    "crates/my-demo/src/bin/cli.rs",
    "crates/custom-pkg/examples/use_lib_name.rs",
    "crates/custom-pkg/examples/wrong_pkg_name.rs",
    "crates/bin-only/src/bin/extra.rs",
  ];
  for raw_path in checked_files {
    let repo_path = RepoPath::new(raw_path);
    let cli_prefix: Vec<_> = all_diagnostics
      .iter()
      .filter(|d| d.file == repo_path && d.rule == "rust-use-prefix")
      .cloned()
      .collect();
    let lsp_prefix: Vec<_> = check_language_file(&vfs, &config, &repo_path)
      .expect("check_language_file")
      .into_iter()
      .filter(|d| d.rule == "rust-use-prefix")
      .collect();
    assert_eq!(cli_prefix, lsp_prefix, "CLI vs LSP mismatch for {raw_path}");
  }

  let flagged_files: BTreeSet<&str> = all_diagnostics
    .iter()
    .filter(|d| d.rule == "rust-use-prefix")
    .map(|d| d.file.as_str())
    .collect();
  let expected_flagged = BTreeSet::from([
    "crates/bin-only/src/bin/extra.rs",
    "crates/custom-pkg/examples/wrong_pkg_name.rs",
    "crates/my-demo/src/helper.rs",
  ]);
  assert_eq!(flagged_files, expected_flagged, "{all_diagnostics:?}");
}

#[test]
fn enforces_outline_and_stepdown_on_testing_modules_while_allowing_fake_casts() {
  let archive = r#"
-- crates/demo/Cargo.toml --
[package]
name = "demo"
version = "0.1.0"
edition = "2024"
-- crates/demo/src/testing/fake_clock.rs --
fn leaf() -> u32 {
  fn nested_in_testing() {}
  nested_in_testing();
  1
}

pub fn inverted_public(fast: bool, strict: bool) -> u32 {
  let _ = (fast, strict);
  leaf()
}

#[test]
fn inline_test_in_testing_helper() {}
-- web-ui/src/testing/fake_dom.ts --
function helper(): number {
  return 1 as unknown as number;
}

export function buildDom(): number {
  return helper();
}
-- tools/testing/git_repo.py --
def _low() -> int:
  return 1


def make_repo() -> int:
  return _low()
-- web-ui/src/testing/fake_dom_test.ts --
function localHelper(): number {
  return 1;
}

export function suiteCase(): number {
  return localHelper();
}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let config = sample_config();
  let diagnostics = check_all_languages(&vfs, &config).expect("check_languages");

  assert!(
    diagnostics.iter().any(|d| {
      d.file.as_str() == "crates/demo/src/testing/fake_clock.rs" && d.rule == "rust-public-first"
    }),
    "{diagnostics:?}"
  );
  for expected_rule in ["rust-no-inline-tests", "no-nested-named-fns", "no-ambiguous-bool-params"] {
    assert!(
      diagnostics.iter().any(|d| {
        d.file.as_str() == "crates/demo/src/testing/fake_clock.rs" && d.rule == expected_rule
      }),
      "missing {expected_rule} on testing/*.rs: {diagnostics:?}"
    );
  }
  assert!(
    diagnostics
      .iter()
      .any(|d| d.file.as_str() == "web-ui/src/testing/fake_dom.ts" && d.rule == "ts-public-first"),
    "{diagnostics:?}"
  );
  assert!(
    !diagnostics
      .iter()
      .any(|d| d.file.as_str() == "web-ui/src/testing/fake_dom.ts" && d.rule == "no-suppression"),
    "testing/*.ts fakes must retain `as unknown as T` allowance: {diagnostics:?}"
  );
  assert!(
    diagnostics
      .iter()
      .any(|d| d.file.as_str() == "tools/testing/git_repo.py" && d.rule == "py-public-first"),
    "{diagnostics:?}"
  );
  assert!(
    !diagnostics.iter().any(|d| {
      d.file.as_str() == "web-ui/src/testing/fake_dom_test.ts" && d.rule == "ts-public-first"
    }),
    "*_test.ts suites inside testing/ must relax outline ordering: {diagnostics:?}"
  );
}

fn sample_config() -> TarskiConfig {
  TarskiConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: RepoPath::new("AGENTS.md"),
      agents_md_soft_max_bytes: 15_000,
      banned_barrel_filenames: vec!["index.ts".to_owned()],
      banned_extensions: vec![".js".to_owned()],
      banned_hub_stems: vec!["utils".to_owned()],
      binary_asset_extensions: Vec::new(),
      max_dir_stems: 12,
      max_doc_fence_columns: 100,
      max_file_bytes: None,
      max_file_lines: None,
      project_manifest_path: RepoPath::new("project.toml"),
      use_gitignore: true,
      waivers_path: RepoPath::new("tarski_waivers.toml"),
    },
    targets: vec![
      TargetSpec {
        id: "s0".to_owned(),
        paths: vec![".clippy.toml".to_owned(), "tarski.toml".to_owned()],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "s1".to_owned(),
        paths: vec!["crates/**".to_owned(), "web-ui/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "s2".to_owned(),
        paths: vec!["docs/**".to_owned()],
        stratum: Stratum::S2,
        ..TargetSpec::default()
      },
    ],
    topology: TopologyConfig {
      allowed_suppression_paths: BTreeSet::from([RepoPath::new(
        "web-ui/src/worker/worker_transport.ts",
      )]),
      host_packages: BTreeSet::from([RepoPath::new("crates/app_server")]),
      ..TopologyConfig::default()
    },
    ..TarskiConfig::default()
  }
}
