use std::collections::BTreeSet;

use super::check_languages;
use crate::config::{GeneralConfig, RepoLintConfig, Stratum, TargetSpec, TopologyConfig};
use crate::rules::proofs::gfm_heading_slugs;
use crate::test_support::parse_txtar;
use crate::vfs::RepoVfs;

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

  let mut cfg = sample_config();
  cfg.general.max_doc_fence_columns = 80;
  let diags = check_languages(&vfs, &cfg).expect("languages");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("md-fence-width"));
  assert!(rules.contains("proof-ref-anchor"));
  assert_eq!(diags.iter().filter(|d| d.rule == "proof-ref-anchor").count(), 4, "{diags:?}");
  assert_eq!(diags.len(), 5, "{diags:?}");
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
  let diags = check_languages(&vfs, &sample_config()).expect("language check");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();

  assert!(rules.contains("comment-hygiene"));
  assert!(rules.contains("rust-no-inline-tests"));
  assert!(rules.contains("rust-test-name-prefix"));
  assert!(rules.contains("rust-hermetic-test"));
  assert!(rules.contains("no-suppression"));
  assert!(rules.contains("ts-no-homogeneous-tuple"));
  assert!(rules.contains("rust-syntax-error"));
  assert!(rules.contains("ts-syntax-error"));
  assert_eq!(
    diags.iter().filter(|d| d.rule == "ts-no-homogeneous-tuple").count(),
    2,
    "expected both export function and arrow helper tuple returns to fire: {diags:?}"
  );
  assert_eq!(
    diags.iter().filter(|d| d.rule == "no-suppression").count(),
    7,
    "expected @ts-nocheck, unauthorized helper directive, helper cast, and 4 malformed worker_transport directives to fire while valid boundary directive passes: {diags:?}"
  );
  assert!(
    diags.iter().filter(|d| d.rule == "rust-hermetic-test").count() >= 3,
    "expected std::net, use tokio::time::sleep, and time::sleep to fire: {diags:?}"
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
  let diags = check_languages(&vfs, &sample_config()).expect("language check");
  assert_eq!(
    diags.iter().filter(|d| d.rule == "rust-no-library-test-hooks").count(),
    2,
    "expected S1 library impl hook and free fn hook to fire while host_packages hook passes: {diags:?}"
  );
  assert_eq!(diags.len(), 2, "{diags:?}");
}

fn sample_config() -> RepoLintConfig {
  RepoLintConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: "AGENTS.md".to_owned(),
      agents_md_soft_max_bytes: 15_000,
      banned_barrel_filenames: vec!["index.ts".to_owned()],
      banned_extensions: vec![".js".to_owned()],
      banned_hub_stems: vec!["utils".to_owned()],
      baseline_path: "repo_lint_waivers.toml".to_owned(),
      max_directory_stems: 12,
      max_doc_fence_columns: 100,
      max_file_bytes: None,
      max_file_lines: None,
      project_manifest_path: "project.toml".to_owned(),
    },
    targets: vec![
      TargetSpec {
        id: "s0".to_owned(),
        paths: vec![".clippy.toml".to_owned(), "repo_lint.toml".to_owned()],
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
      allowed_suppression_paths: BTreeSet::from([
        "web-ui/src/worker/worker_transport.ts".to_owned()
      ]),
      host_packages: BTreeSet::from(["crates/app_server".to_owned()]),
      ..TopologyConfig::default()
    },
    ..RepoLintConfig::default()
  }
}
