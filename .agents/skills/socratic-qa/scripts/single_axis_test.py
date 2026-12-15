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
  opts = ["(Recommended \u2014 zero deps) Use flat slice", "Use boxed trait"]
  assert single_axis.is_single_axis_modal_ready(q, opts)
  assert single_axis.validate_question_text(42) == "Question text must be a non-empty string."
  assert single_axis.validate_options("not-a-list") is not None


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
