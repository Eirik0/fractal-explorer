use super::check_rust_attribute_order;
use crate::diagnostics::{Diagnostic, RepoPath, apply_text_edits, select_non_overlapping_edits};
use crate::rules::text_fix::{LineIndex, SourceLineContext};

fn run_checks(source: &str) -> Vec<Diagnostic> {
  let parsed = syn::parse_file(source).expect("parse rust");
  let lines = LineIndex::new(source);
  let path = RepoPath::new("crates/demo/src/packet.rs");
  let context = SourceLineContext { path: &path, source, lines: &lines };
  let mut diagnostics = Vec::new();
  check_rust_attribute_order(&context, &parsed, &mut diagnostics);
  diagnostics
}

#[test]
fn enforces_canonical_outer_attribute_order_and_cfg_attr_rank_inheritance() {
  let valid = r#"
/// Documented repr-C configuration record.
#[cfg(unix)]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
#[must_use]
pub struct Packet {
  pub len: u32,
}

impl Packet {
  /// Returns packet byte length.
  #[must_use]
  #[inline]
  #[cfg_attr(target_arch = "x86_64", expect(clippy::inline_always, reason = "ok"))]
  pub const fn byte_len(self) -> u32 {
    self.len
  }
}
"#;
  assert_eq!(run_checks(valid), Vec::new());

  let bad = r"
#[must_use]
// Keep representation ABI-stable.
#[repr(C)]
#[derive(Clone, Debug)]
/// First doc line.
/// Second doc line.
pub struct Inverted(pub u32);
";
  let pass1 = run_checks(bad);
  assert!(pass1.iter().any(|d| d.rule == "rust-attribute-order" && !d.edits.is_empty()));

  let edits1 =
    select_non_overlapping_edits(bad, &RepoPath::new("crates/demo/src/packet.rs"), &pass1);
  let fixed = apply_text_edits(bad, &edits1).unwrap();

  let expected = r"
/// First doc line.
/// Second doc line.
// Keep representation ABI-stable.
#[repr(C)]
#[derive(Clone, Debug)]
#[must_use]
pub struct Inverted(pub u32);
";
  assert_eq!(fixed, expected);
  assert!(run_checks(&fixed).is_empty(), "idempotency failed: {:?}", run_checks(&fixed));
}

#[test]
fn bails_on_rank_straddling_cfg_attr_or_mid_stack_banners() {
  let with_banner = "\
#[must_use]

// Standalone banner between attributes

/// Doc comment below banner.
pub fn demo() -> u32 { 1 }
";
  let banner_diagnostics = run_checks(with_banner);
  assert_eq!(banner_diagnostics.len(), 1);
  assert!(
    banner_diagnostics[0].edits.is_empty(),
    "mid-stack banner comment must stay diagnostic-only"
  );

  let straddling = r#"
#[cfg_attr(feature = "x", derive(Clone), must_use)]
#[serde(transparent)]
pub struct Straddled(pub u32);
"#;
  let straddle_diagnostics = run_checks(straddling);
  assert_eq!(straddle_diagnostics.len(), 1);
  assert!(
    straddle_diagnostics[0].edits.is_empty(),
    "rank-straddling cfg_attr must stay diagnostic-only"
  );

  let multiline_first_attribute = "\
/* Multi-line note
   attached to must_use */
#[must_use]
/// Doc comment.
pub struct MultiLineAbove;
";
  let multiline_diagnostics = run_checks(multiline_first_attribute);
  assert_eq!(multiline_diagnostics.len(), 1);
  assert!(
    multiline_diagnostics[0].edits.is_empty(),
    "multi-line block comment attached above first outer attr must stay diagnostic-only"
  );

  let trailing_previous_item = "\
pub struct Prev {} /* single-line trailing comment */
#[must_use]
/// Doc comment.
pub struct Next;
";
  let previous_diagnostics = run_checks(trailing_previous_item);
  let previous_edits = select_non_overlapping_edits(
    trailing_previous_item,
    &RepoPath::new("crates/demo/src/packet.rs"),
    &previous_diagnostics,
  );
  let previous_fixed = apply_text_edits(trailing_previous_item, &previous_edits).unwrap();
  assert_eq!(
    previous_fixed,
    "pub struct Prev {} /* single-line trailing comment */\n/// Doc comment.\n#[must_use]\npub struct Next;\n"
  );
}
