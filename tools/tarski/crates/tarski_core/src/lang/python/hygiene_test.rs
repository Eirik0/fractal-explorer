use ruff_python_ast::PySourceType;

use super::{check_python_comments_and_suppressions, count_python_suppressions};
use crate::diagnostics::RepoPath;

#[test]
fn detects_single_and_multi_hash_suppressions_while_allowing_decoder_report_any() {
  let decoders_path = RepoPath::new("tools/ci/decoders.py");
  let other_path = RepoPath::new("tools/ci/other.py");
  let rejected = [
    "x = 1  # noqa: S603\n",
    "x = 1  ## noqa: S603\n",
    "### ruff: noqa\nx = 1\n",
    "# flake8: noqa\nx = 1\n",
    "x = 1  ## type: ignore[arg-type]\n",
    "x = 1  ## pyright: ignore[reportUnknownVariableType]\n",
    "x = 1  ## pyright: ignore[reportAny]\n",
    "x = 1  # pyright:ignore[reportAny]\n",
    "## pyright: basic\nx = 1\n",
    "# pyright: reportAny=false\nx = 1\n",
    "x = 1  # pyright: ignore[reportAny]  ## pyright:ignore\n",
  ];
  for specimen in rejected {
    let parsed = ruff_python_parser::parse_unchecked_source(specimen, PySourceType::Python);
    let mut diagnostics = Vec::new();
    check_python_comments_and_suppressions(
      &decoders_path,
      specimen,
      parsed.tokens(),
      true,
      &mut diagnostics,
    );
    assert!(
      diagnostics.iter().any(|d| d.rule == "no-suppression" && d.span.is_some()),
      "expected no-suppression for `{specimen}`, got {diagnostics:?}"
    );
    assert_eq!(count_python_suppressions(specimen, true), (0, 1), "{specimen}");
  }

  let allowed = "value = decode()  # pyright: ignore[reportAny]\n";
  let parsed_ok = ruff_python_parser::parse_unchecked_source(allowed, PySourceType::Python);
  let mut allowed_diagnostics = Vec::new();
  check_python_comments_and_suppressions(
    &decoders_path,
    allowed,
    parsed_ok.tokens(),
    true,
    &mut allowed_diagnostics,
  );
  assert!(allowed_diagnostics.is_empty(), "{allowed_diagnostics:?}");
  assert_eq!(count_python_suppressions(allowed, true), (1, 0));

  let mut unauthorized_diagnostics = Vec::new();
  check_python_comments_and_suppressions(
    &other_path,
    allowed,
    parsed_ok.tokens(),
    false,
    &mut unauthorized_diagnostics,
  );
  assert_eq!(unauthorized_diagnostics.len(), 1);
  assert_eq!(unauthorized_diagnostics[0].rule, "no-suppression");
  assert_eq!(count_python_suppressions(allowed, false), (0, 1));
}

#[test]
fn flags_banners_and_untracked_todos_without_docstrings_or_mid_word_false_positives() {
  let clean = "\
\"\"\"Docstring example: run()  # noqa: S603\"\"\"
# Explain URL anchor foo#noqa and tag#type:ignore safely
# Retire legacy noqa comments from prose without triggering suppression counts.
# AUTODOC_HELPER_NOTE without untracked markers
value = \"# type: ignore\"
";
  let parsed_clean = ruff_python_parser::parse_unchecked_source(clean, PySourceType::Python);
  let mut clean_diagnostics = Vec::new();
  check_python_comments_and_suppressions(
    &RepoPath::new("tools/clean.py"),
    clean,
    parsed_clean.tokens(),
    false,
    &mut clean_diagnostics,
  );
  assert!(clean_diagnostics.is_empty(), "{clean_diagnostics:?}");
  assert_eq!(count_python_suppressions(clean, false), (0, 0));

  let noisy = "# ----- Section -----\n# AUTODOC_TODO_NOTE and FIXME: tighten bound\n";
  let parsed_noisy = ruff_python_parser::parse_unchecked_source(noisy, PySourceType::Python);
  let mut noisy_diagnostics = Vec::new();
  check_python_comments_and_suppressions(
    &RepoPath::new("tools/noisy.py"),
    noisy,
    parsed_noisy.tokens(),
    false,
    &mut noisy_diagnostics,
  );
  assert_eq!(noisy_diagnostics.len(), 2, "{noisy_diagnostics:?}");
  assert!(noisy_diagnostics.iter().all(|d| d.rule == "comment-hygiene" && d.span.is_some()));
}
