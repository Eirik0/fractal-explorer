use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::{check_outline, gfm_heading_slugs};
use crate::config::{GeneralConfig, RepoLintConfig, StrataConfig, TopologyConfig, parse_txtar};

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
-- crates/core/src/lib.rs --
// doc-ref: math_01_ieee754_and_kernels.md#nan-safe-escape-time-bailout-polarities
// doc-ref: math_01_ieee754_and_kernels.md#missing-theorem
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
      banned_barrel_filenames: Vec::new(),
      banned_extensions: Vec::new(),
      banned_hub_stems: Vec::new(),
      baseline_path: "repo_lint_baseline.json".to_owned(),
      max_directory_stems: 12,
      max_doc_fence_columns: 80,
    },
    strata: StrataConfig {
      s0: Vec::new(),
      s1: vec!["crates/**".to_owned()],
      s2: vec!["docs/**".to_owned()],
    },
    topology: TopologyConfig {
      allowed_suppression_paths: BTreeSet::new(),
      host_packages: BTreeSet::new(),
      peer_family_dirs: BTreeSet::new(),
      s1_crate_allowed_deps: BTreeMap::new(),
      s2_smoke_tests: BTreeSet::new(),
      shell_entrypoints: BTreeSet::new(),
    },
    thresholds: Vec::new(),
    contracts: Vec::new(),
  };

  let paths: Vec<String> = files.keys().cloned().collect();
  let diags = check_outline(&temp, &cfg, &paths).expect("outline");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("md-fence-width"));
  assert!(rules.contains("doc-ref-anchor"));
  assert_eq!(diags.len(), 2);
  drop(fs::remove_dir_all(&temp));
}
