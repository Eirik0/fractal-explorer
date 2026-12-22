use super::{check_proof_document_symbols_file, load_proof_corpus, slugify_gfm};
use crate::config::ProofsConfig;
use crate::diagnostics::RepoPath;
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

#[test]
fn loads_proof_corpus_builds_slugs_and_checks_single_document_symbols() {
  assert_eq!(slugify_gfm("NaN-Safe Bailout & FMA"), "nan-safe-bailout--fma");

  let archive = r"
-- docs/proofs/math_01_bounds.md --
# Math

## Bound Theorem

**Symbols:** `missing_fn` in `crates/core/src/lib.rs`.

Proof text.
-- crates/core/src/lib.rs --
pub fn present_fn() {}
";
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let cfg = ProofsConfig::default();
  let mut diags = Vec::new();
  let corpus = load_proof_corpus(&vfs, &cfg, &mut diags).expect("corpus");
  assert!(diags.is_empty(), "{diags:?}");
  check_proof_document_symbols_file(
    &vfs,
    &corpus,
    &cfg,
    &RepoPath::new("docs/proofs/math_01_bounds.md"),
    &mut diags,
  )
  .expect("check single proof doc");
  assert_eq!(diags.len(), 1, "{diags:?}");
  assert_eq!(diags[0].rule, "proof-symbol-parity");
}
