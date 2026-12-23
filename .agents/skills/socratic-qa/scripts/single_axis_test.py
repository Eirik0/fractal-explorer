"""Unit and Hypothesis property tests for the shared single_axis modal validator."""

from hypothesis import given, settings, strategies as st

import ask_guard
import single_axis


_ADVERSARIAL_FRAGMENTS: tuple[str, ...] = (
  "(Recommended) ",
  "(Recommended \u2014 fast) ",
  "(recommended \u2014 ",
  "(Recommended: fast) ",
  "part 1",
  "part 2",
  "(1)",
  "(2)",
  "(a)",
  "(b)",
  "[1]",
  "[2]",
  " ; ",
  "?",
  "\n",
  "\r",
  "Yes",
  "No",
  "Other",
  "Other: custom",
  "`a; b?`",
  "(a; b)",
  "[a; b]",
  "Alpha + Fast",
  "Alpha + Safe",
  "Beta + Fast",
  "Beta + Safe",
  "What would you like to do next?",
  "How should we proceed?",
  "Ready to commit?",
  "Confirm the plan?",
)
_STRUCTURED_TEXT: st.SearchStrategy[str] = st.builds(
  "".join,
  st.lists(
    st.one_of(st.sampled_from(_ADVERSARIAL_FRAGMENTS), st.text(max_size=60)),
    min_size=1,
    max_size=4,
  ),
)


def test_strip_leading_recommended_tag_and_qualified_recommended_prefixes() -> None:
  assert single_axis.strip_leading_recommended_tag("(Recommended \u2014 S0) Use DAG") == "Use DAG"
  assert single_axis.strip_leading_recommended_tag("Recommended: Keep flat") == "Keep flat"
  assert (
    single_axis.strip_leading_recommended_tag("(Recommended \u2014 unclosed (fast)")
    == "(Recommended \u2014 unclosed (fast)"
  )

  q = "Which representation should this module use?"
  options = ["(Recommended \u2014 zero deps) Use flat slice", "Use boxed trait"]
  assert single_axis.is_single_axis_modal_ready(q, options)
  assert single_axis.validate_question_text(42) == "Question text must be a non-empty string."
  assert single_axis.validate_options("not-a-list") is not None


def test_meta_proceed_and_confirm_leading_phrases_are_denied_without_blocking_mid_sentence() -> (
  None
):
  denied_questions = (
    "What would you like to do next?",
    "How should we proceed with the rollout?",
    "How would you like to proceed on this branch?",
    "How would we proceed after fixing lint?",
    "Ready to commit these changes now?",
    "Ready to proceed with the migration?",
    "Ready to push this branch to origin?",
    "Confirm that we should enable the check?",
    "Confirm the target directory before editing?",
  )
  for question in denied_questions:
    error = single_axis.validate_question_text(question)
    assert error is not None, f"expected meta/proceed denial for {question!r}"
    assert "meta 'what next / how to proceed / confirm'" in error

  allowed_questions = (
    "Should the UI confirm destructive resets before clearing cached tiles?",
    "Which validator should confirm schema parity at Stage 0?",
    "How should the worker proceed when the WebSocket drops mid-frame?",
    "Should `ready to commit` status badges render in the footer?",
  )
  for question in allowed_questions:
    assert single_axis.validate_question_text(question) is None, question


@settings(max_examples=40)
@given(
  question=_STRUCTURED_TEXT,
  options=st.lists(_STRUCTURED_TEXT, min_size=0, max_size=6),
)
def test_single_axis_modal_ready_projects_ask_guard_verdict_directly(
  question: str,
  options: list[str],
) -> None:
  verdict = ask_guard.evaluate_questions(
    [{"question": question, "options": options, "is_multi_select": False}]
  )
  assert single_axis.is_single_axis_modal_ready(question, options) == (verdict.decision == "allow")
