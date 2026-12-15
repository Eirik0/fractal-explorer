use std::collections::BTreeSet;
use std::fs;

use crate::config::{GeneralConfig, RepoLintConfig, Stratum, TargetSpec, parse_txtar};
use crate::outline::check_outline;

const VALID_PROOF_PARITY_ARCHIVE: &str = r"
-- docs/proofs/math_01_bounds.md --
# Math Proofs

## Exponential Zoom Invariance

**Symbols:** `ZOOM_CAP`, `Space::{new, zoom}` in `crates/core/src/space.rs`;
`Viewport::applyZoom` in `web-ui/src/viewport.ts`.

Proof body.
-- crates/core/src/space.rs --
pub const ZOOM_CAP: f64 = 0.5;

pub struct Space;

impl Space {
  /// Constructs a space.
  #[must_use]
  pub const fn new() -> Self {
    Self
  }

  /// Zooms the space.
  ///
  /// `doc-ref: math_01#exponential-zoom-invariance`
  pub fn zoom(&mut self) {}
}
-- web-ui/src/viewport.ts --
export class Viewport {
  /**
   * Applies zoom delta.
   *
   * `doc-ref: math_01#exponential-zoom-invariance`
   */
  applyZoom(): void {
    // Plain implementation comment:
    // doc-ref: math_01#exponential-zoom-invariance
  }
}
-- tools/helper.py --
def compute() -> int:
  # doc-ref: math_01#exponential-zoom-invariance
  return 1
";

const INVALID_PROOF_PARITY_ARCHIVE: &str = r#"
-- docs/proofs/bad_name.md --
# Bad Filename
-- docs/proofs/math_01_first.md --
# Math First

## Orphaned Theorem With Bad Symbol

**Symbols:** `Space::MISSING_MEMBER` in `crates/core/src/space.rs`;
`compute` in `tools/helper.py`.

**Symbols:** `Space` in `crates/core/src/space.rs`.

### Subsection Heading

Body.

## Orphaned Theorem With Bad Symbol

**Symbols:** `Space` in `crates/core/src/space.rs`.

## Cited Theorem Missing Symbols Header

Body without symbols paragraph.
-- docs/proofs/math_01_second.md --
# Duplicate ID
-- tools/helper.py --
TEXT = "line1\
line2"
# doc-ref: math_01#subsection-heading
def compute() -> int:
  return 1
-- crates/core/src/space.rs --
pub struct Space;

impl Space {
  /// Missing blank separator above doc-ref pill:
  /// `doc-ref: math_01#cited-theorem-missing-symbols-header`
  pub fn one(&self) {}

  /// See `doc-ref: math_01_first.md#cited-theorem-missing-symbols-header`.
  pub fn two(&self) {}

  pub fn three(&self) {
    // (`doc-ref: math_01#cited-theorem-missing-symbols-header`).
  }

  pub fn four(&self) {
    // doc-ref: math_01#math-first
  }
}
"#;

#[test]
fn enforces_unique_short_proof_ids_doc_vs_plain_grammar_and_bidirectional_symbol_parity() {
  let valid_files = parse_txtar(VALID_PROOF_PARITY_ARCHIVE);
  let valid_dir = std::env::temp_dir().join(format!("repo_lint_proof_ok_{}", std::process::id()));
  write_fixture_tree(&valid_dir, &valid_files);
  let valid_paths: Vec<String> = valid_files.keys().cloned().collect();
  let valid_diags = check_outline(&valid_dir, &sample_outline_cfg(), &valid_paths).expect("ok");
  assert!(valid_diags.is_empty(), "{valid_diags:?}");
  drop(fs::remove_dir_all(&valid_dir));

  let bad_files = parse_txtar(INVALID_PROOF_PARITY_ARCHIVE);
  let bad_dir = std::env::temp_dir().join(format!("repo_lint_proof_bad_{}", std::process::id()));
  write_fixture_tree(&bad_dir, &bad_files);
  let bad_paths: Vec<String> = bad_files.keys().cloned().collect();
  let bad_diags = check_outline(&bad_dir, &sample_outline_cfg(), &bad_paths).expect("bad");

  assert_eq!(bad_diags.iter().filter(|d| d.rule == "proof-id").count(), 2, "{bad_diags:?}");
  assert_eq!(bad_diags.iter().filter(|d| d.rule == "doc-ref-anchor").count(), 5, "{bad_diags:?}");
  assert_eq!(
    bad_diags.iter().filter(|d| d.rule == "proof-symbol-parity").count(),
    7,
    "{bad_diags:?}"
  );
  let py_diag = bad_diags
    .iter()
    .find(|d| d.file == "tools/helper.py" && d.rule == "doc-ref-anchor")
    .expect("python h3 doc-ref diagnostic");
  assert_eq!(
    py_diag.line, 3,
    "backslash-continued Python string must keep exact line number: {py_diag:?}"
  );
  assert!(
    bad_diags
      .iter()
      .any(|d| d.rule == "proof-symbol-parity" && d.message.contains("unsupported extension")),
    "expected explicit unsupported-extension diagnostic for .py target: {bad_diags:?}"
  );
  assert!(
    bad_diags
      .iter()
      .any(|d| d.rule == "proof-symbol-parity" && d.message.contains("Duplicate `**Symbols:**`")),
    "expected duplicate Symbols paragraph diagnostic: {bad_diags:?}"
  );
  assert!(
    bad_diags
      .iter()
      .any(|d| d.rule == "proof-symbol-parity" && d.message.contains("Duplicate heading anchor")),
    "expected duplicate heading slug diagnostic: {bad_diags:?}"
  );
  let rules: BTreeSet<&str> = bad_diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("proof-id"));
  assert!(rules.contains("doc-ref-anchor"));
  assert!(rules.contains("proof-symbol-parity"));
  drop(fs::remove_dir_all(&bad_dir));
}

fn write_fixture_tree(root: &std::path::Path, files: &std::collections::BTreeMap<String, String>) {
  drop(fs::remove_dir_all(root));
  for (rel, body) in files {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
      fs::create_dir_all(parent).expect("mkdir");
    }
    fs::write(full, body).expect("write");
  }
}

fn sample_outline_cfg() -> RepoLintConfig {
  RepoLintConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: "AGENTS.md".to_owned(),
      agents_md_soft_max_bytes: 15_000,
      baseline_path: "repo_lint_baseline.json".to_owned(),
      max_directory_stems: 12,
      max_doc_fence_columns: 100,
      project_manifest_path: "project.toml".to_owned(),
      ..GeneralConfig::default()
    },
    targets: vec![
      TargetSpec {
        id: "crates".to_owned(),
        paths: vec!["crates/**".to_owned(), "web-ui/**".to_owned()],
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
  }
}
