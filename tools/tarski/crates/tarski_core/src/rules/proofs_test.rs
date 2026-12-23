use std::collections::BTreeSet;

use crate::CheckDomain;
use crate::config::{GeneralConfig, Stratum, TargetSpec, TarskiConfig};
use crate::diagnostics::{Diagnostic, TarskiError};
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

fn check_proofs_domain(
  vfs: &RepoVfs,
  config: &TarskiConfig,
) -> Result<Vec<Diagnostic>, TarskiError> {
  crate::check_vfs_domains(vfs, config, &BTreeSet::from([CheckDomain::Proofs]))
}

const VALID_PROOF_PARITY_ARCHIVE: &str = r##"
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
  /// `proof-ref: math_01#exponential-zoom-invariance`
  pub fn zoom(&mut self) {}
}
-- web-ui/src/viewport.ts --
export class Viewport {
  /**
   * Applies zoom delta.
   *
   * `proof-ref: math_01#exponential-zoom-invariance`
   */
  applyZoom(): void {
    // Plain implementation comment:
    // proof-ref: math_01#exponential-zoom-invariance
  }
}
-- tools/helper.py --
RAW_DIR = r"C:\tools\\"
NESTED_TEXT = f"{str("# proof-ref: math_01#ignored-inside-nested-quote")}"

def compute() -> int:
  # proof-ref: math_01#exponential-zoom-invariance
  return 1
"##;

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
# proof-ref: math_01#subsection-heading
def compute() -> int:
  return 1
-- crates/core/src/space.rs --
pub struct Space;

impl Space {
  /// Missing blank separator above proof-ref pill:
  /// `proof-ref: math_01#cited-theorem-missing-symbols-header`
  pub fn one(&self) {}

  /// See `proof-ref: math_01_first.md#cited-theorem-missing-symbols-header`.
  pub fn two(&self) {}

  pub fn three(&self) {
    // (`proof-ref: math_01#cited-theorem-missing-symbols-header`).
  }

  pub fn four(&self) {
    // proof-ref: math_01#math-first
  }
}
"#;

#[test]
fn enforces_unique_short_proof_ids_doc_vs_plain_grammar_and_bidirectional_symbol_parity() {
  let valid_vfs = RepoVfs::from_utf8_memory(parse_txtar(VALID_PROOF_PARITY_ARCHIVE));
  let valid_diagnostics = check_proofs_domain(&valid_vfs, &sample_outline_config()).expect("ok");
  assert!(valid_diagnostics.is_empty(), "{valid_diagnostics:?}");

  let bad_vfs = RepoVfs::from_utf8_memory(parse_txtar(INVALID_PROOF_PARITY_ARCHIVE));
  let bad_diagnostics = check_proofs_domain(&bad_vfs, &sample_outline_config()).expect("bad");

  assert_eq!(
    bad_diagnostics.iter().filter(|d| d.rule == "proof-id").count(),
    2,
    "{bad_diagnostics:?}"
  );
  assert_eq!(
    bad_diagnostics.iter().filter(|d| d.rule == "proof-ref-anchor").count(),
    5,
    "{bad_diagnostics:?}"
  );
  assert_eq!(
    bad_diagnostics.iter().filter(|d| d.rule == "proof-symbol-parity").count(),
    7,
    "{bad_diagnostics:?}"
  );
  let python_diagnostic = bad_diagnostics
    .iter()
    .find(|d| d.file.as_str() == "tools/helper.py" && d.rule == "proof-ref-anchor")
    .expect("python h3 proof-ref diagnostic");
  assert_eq!(
    python_diagnostic.line, 3,
    "backslash-continued Python string must keep exact line number: {python_diagnostic:?}"
  );
  assert!(
    bad_diagnostics
      .iter()
      .any(|d| d.rule == "proof-symbol-parity" && d.message.contains("unsupported extension")),
    "expected explicit unsupported-extension diagnostic for .py target: {bad_diagnostics:?}"
  );
  assert!(
    bad_diagnostics
      .iter()
      .any(|d| d.rule == "proof-symbol-parity" && d.message.contains("Duplicate `**Symbols:**`")),
    "expected duplicate Symbols paragraph diagnostic: {bad_diagnostics:?}"
  );
  assert!(
    bad_diagnostics
      .iter()
      .any(|d| d.rule == "proof-symbol-parity" && d.message.contains("Duplicate heading anchor")),
    "expected duplicate heading slug diagnostic: {bad_diagnostics:?}"
  );
  let rules: BTreeSet<&str> = bad_diagnostics.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("proof-id"));
  assert!(rules.contains("proof-ref-anchor"));
  assert!(rules.contains("proof-symbol-parity"));
}

#[test]
fn respects_custom_declarative_proofs_dir_and_prefix() {
  let archive = r"
-- specs/invariants/net_01_protocol.md --
# Protocol Invariants

## Frame Header Alignment

**Symbols:** `encode` in `crates/core/src/frame.rs`.

Proof body.
-- crates/core/src/frame.rs --
/// Encodes frame headers.
///
/// `spec-ref: net_01#frame-header-alignment`
pub fn encode() {}
";
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let mut config = sample_outline_config();
  config.proofs = crate::config::ProofsConfig {
    dir: "specs/invariants".to_owned(),
    prefix: "spec-ref".to_owned(),
  };
  let diagnostics = check_proofs_domain(&vfs, &config).expect("custom proofs config");
  assert!(diagnostics.is_empty(), "unexpected diagnostics for custom [proofs]: {diagnostics:?}");

  let broken_vfs = vfs.with_overlay(
    &crate::diagnostics::RepoPath::new("specs/invariants/net_01_protocol.md"),
    b"# Protocol Invariants\n\n## Frame Header Alignment\n\n**Symbols:** `encode` in `crates/core/src/frame.rs`.\n\nBroken `spec-ref: net_01#missing-anchor`.\n".to_vec(),
  );
  let broken_diagnostics =
    check_proofs_domain(&broken_vfs, &config).expect("custom proofs broken ref");
  assert!(
    broken_diagnostics.iter().any(|d| {
      d.rule == "proof-ref-anchor" && d.file.as_str() == "specs/invariants/net_01_protocol.md"
    }),
    "custom [proofs].dir must still validate markdown proof-ref anchors: {broken_diagnostics:?}"
  );
}

fn sample_outline_config() -> TarskiConfig {
  TarskiConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: crate::diagnostics::RepoPath::new("AGENTS.md"),
      agents_md_soft_max_bytes: 15_000,
      max_dir_stems: 12,
      max_doc_fence_columns: 100,
      project_manifest_path: crate::diagnostics::RepoPath::new("project.toml"),
      waivers_path: crate::diagnostics::RepoPath::new("tarski_waivers.toml"),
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
    ..TarskiConfig::default()
  }
}
