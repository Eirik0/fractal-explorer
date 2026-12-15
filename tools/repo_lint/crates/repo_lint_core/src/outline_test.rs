use std::collections::BTreeSet;

use super::{check_outline, gfm_heading_slugs};
use crate::config::{GeneralConfig, RepoLintConfig, Stratum, TargetSpec};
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

  let cfg = RepoLintConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: "AGENTS.md".to_owned(),
      agents_md_soft_max_bytes: 15_000,
      baseline_path: "repo_lint_waivers.toml".to_owned(),
      max_directory_stems: 12,
      max_doc_fence_columns: 80,
      project_manifest_path: "project.toml".to_owned(),
      ..GeneralConfig::default()
    },
    targets: vec![
      TargetSpec {
        id: "crates".to_owned(),
        paths: vec!["crates/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "docs".to_owned(),
        paths: vec!["docs/**".to_owned()],
        stratum: Stratum::S2,
        ..TargetSpec::default()
      },
    ],
    ..RepoLintConfig::default()
  };

  let diags = check_outline(&vfs, &cfg).expect("outline");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("md-fence-width"));
  assert!(rules.contains("proof-ref-anchor"));
  assert_eq!(diags.iter().filter(|d| d.rule == "proof-ref-anchor").count(), 4, "{diags:?}");
  assert_eq!(diags.len(), 5, "{diags:?}");
}
