use std::collections::BTreeSet;
use std::fs;

use super::{check_outline, gfm_heading_slugs};
use crate::config::{GeneralConfig, RepoLintConfig, Stratum, TargetSpec, parse_txtar};

#[test]
fn verifies_doc_fence_widths_and_doc_ref_proof_anchors() {
  let archive = r#"
-- docs/proofs/math_01_ieee754_and_kernels.md --
# Proofs

## NaN-Safe Escape-Time Bailout Polarities

Valid proof paragraph.

```rust
let too_wide = "012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789";
```
-- AGENTS.md --
Valid example `doc-ref: math_01_ieee754_and_kernels.md#...` and broken doc-ref: math_01_ieee754_and_kernels.md#stale-in-agents.
-- crates/core/src/lib.rs --
//! Meta mention `doc-ref:` in prose is allowed.
// Sentence-ending punctuation works: See doc-ref: math_01_ieee754_and_kernels.md#nan-safe-escape-time-bailout-polarities.
// doc-ref: math_01_ieee754_and_kernels.md#missing-theorem
// Wildcard ellipsis in Rust is rejected: doc-ref: math_01_ieee754_and_kernels.md#...
// Wrapped citation fails closed: doc-ref:
// math_01_ieee754_and_kernels.md#nan-safe-escape-time-bailout-polarities
pub fn valid() {}
"#;
  let files = parse_txtar(archive);
  let temp = std::env::temp_dir().join(format!("repo_lint_outline_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  for (rel, body) in &files {
    let full = temp.join(rel);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, body).expect("write");
  }

  let slugs =
    gfm_heading_slugs(files.get("docs/proofs/math_01_ieee754_and_kernels.md").expect("md"));
  assert!(slugs.contains("nan-safe-escape-time-bailout-polarities"));

  let cfg = RepoLintConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: "AGENTS.md".to_owned(),
      agents_md_soft_max_bytes: 15_000,
      baseline_path: "repo_lint_baseline.json".to_owned(),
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

  let paths: Vec<String> = files.keys().cloned().collect();
  let diags = check_outline(&temp, &cfg, &paths).expect("outline");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("md-fence-width"));
  assert!(rules.contains("doc-ref-anchor"));
  assert_eq!(diags.iter().filter(|d| d.rule == "doc-ref-anchor").count(), 4, "{diags:?}");
  assert_eq!(diags.len(), 5, "{diags:?}");
  drop(fs::remove_dir_all(&temp));
}
