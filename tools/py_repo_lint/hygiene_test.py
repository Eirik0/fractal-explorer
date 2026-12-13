"""Unit tests for tools.py_repo_lint.hygiene suppression and comment-token verification."""

from tools.py_repo_lint.hygiene import check_comments_and_suppressions, count_python_suppressions


def test_detects_single_and_multi_hash_suppressions_while_allowing_decoder_report_any() -> None:
  for specimen in (
    "x = 1  # noqa: S603\n",
    "x = 1  ## noqa: S603\n",
    "### ruff: noqa\nx = 1\n",
    "x = 1  ## type: ignore[arg-type]\n",
    "x = 1  ## pyright: ignore[reportUnknownVariableType]\n",
    "## pyright: basic\nx = 1\n",
    "x = 1  # pyright: ignore[reportAny]  ## pyright:ignore\n",
  ):
    violations = check_comments_and_suppressions(specimen, allow_report_any=True)
    assert any(rule == "py-no-suppression" for _, rule, _ in violations), specimen
    assert count_python_suppressions(specimen, allow_report_any=True) == (0, 1)

  allowed = "val = decode()  # pyright: ignore[reportAny]\n"
  assert check_comments_and_suppressions(allowed, allow_report_any=True) == ()
  assert count_python_suppressions(allowed, allow_report_any=True) == (1, 0)
  assert len(check_comments_and_suppressions(allowed, allow_report_any=False)) == 1


def test_flags_banners_and_untracked_todos_without_mid_word_false_positives() -> None:
  clean = (
    "# Explain URL anchor foo#noqa and tag#type:ignore safely\n"
    "# AUTODOC_HELPER_NOTE without untracked markers\n"
    "value = 1\n"
  )
  assert check_comments_and_suppressions(clean) == ()

  noisy = "# ----- Section -----\n# FIXME: tighten bound\n"
  rules = [rule for _, rule, _ in check_comments_and_suppressions(noisy)]
  assert rules == ["py-comment-hygiene", "py-comment-hygiene"]
