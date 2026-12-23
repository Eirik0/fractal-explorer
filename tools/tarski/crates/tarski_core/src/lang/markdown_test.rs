use super::check_markdown_file;
use crate::config::TarskiConfig;
use crate::diagnostics::RepoPath;
use crate::rules::proof_symbols::ProofCorpus;
use crate::rules::proofs::ProofRefTracker;

#[test]
fn flags_wide_fenced_code_in_docs_and_ignores_ungoverned_markdown() {
  let wide = "```rust\nlet x = \"01234567890123456789012345678901234567890123456789\";\n```\n";
  let corpus = ProofCorpus::default();
  let mut config = TarskiConfig::default();
  config.general.max_doc_fence_columns = 40;
  let tracker = ProofRefTracker::new(&corpus, &config.proofs);

  let mut doc_diagnostics = Vec::new();
  check_markdown_file(
    (&RepoPath::new("docs/guide.md"), wide),
    &config,
    true,
    Some(&tracker),
    &mut doc_diagnostics,
  );
  assert_eq!(doc_diagnostics.len(), 1);
  assert_eq!(doc_diagnostics[0].rule, "md-fence-width");

  let mut notes_diagnostics = Vec::new();
  check_markdown_file(
    (&RepoPath::new("scratch/notes.md"), wide),
    &config,
    true,
    Some(&tracker),
    &mut notes_diagnostics,
  );
  assert_eq!(notes_diagnostics.len(), 0);
}
