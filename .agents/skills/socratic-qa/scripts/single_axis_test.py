"""Unit and Hypothesis property tests for the shared single_axis modal validator."""

from hypothesis import given, settings, strategies as st

import ask_guard
import single_axis


_ADVERSARIAL_FRAGMENTS: tuple[str, ...] = (
  "(Recommended) ",
  "(Recommended \u2014 fast) ",
  "(recommended \u2014 ",
  "(Recommended: fast) ",
  "(Toss-Up \u2014 Default) ",
  "(Toss-Up - Default) ",
  "(Toss-Up) ",
  "(toss-up \u2014 ",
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
  assert (
    single_axis.strip_leading_recommended_tag("(Toss-Up \u2014 Default) Keep compact")
    == "Keep compact"
  )
  assert (
    single_axis.strip_leading_recommended_tag("(Toss-Up - Default) Keep compact") == "Keep compact"
  )
  assert (
    single_axis.strip_leading_recommended_tag("Toss-Up \u2014 Default: Keep compact")
    == "Keep compact"
  )
  assert single_axis.strip_leading_recommended_tag("Toss-Up: Keep compact") == "Keep compact"
  assert (
    single_axis.strip_leading_recommended_tag("(Toss-Up \u2014 unclosed (fast)")
    == "(Toss-Up \u2014 unclosed (fast)"
  )

  q = "Which representation should this module use?"
  options = ["(Recommended \u2014 zero deps) Use flat slice", "Use boxed trait"]
  assert single_axis.is_single_axis_modal_ready(q, options)
  assert single_axis.validate_question_text(42) == "Question text must be a non-empty string."
  assert single_axis.validate_options("not-a-list") is not None


def test_toss_up_default_prefix_allowed_only_on_first_option_with_ask_guard_parity() -> None:
  question = "Which naming style should the secondary badge use?"
  for prefix in ("(Toss-Up \u2014 Default) ", "(Toss-Up - Default) "):
    valid_options = [f"{prefix}Compact pill label", "Full sentence label"]
    assert single_axis.is_single_axis_modal_ready(question, valid_options)
    verdict = ask_guard.evaluate_questions(
      [{"question": question, "options": valid_options, "is_multi_select": False}]
    )
    assert verdict.decision == "allow", verdict.reason

  invalid_option_lists = (
    ["(Toss-Up) Compact pill label", "Full sentence label"],
    ["(toss-up \u2014 default) Compact pill label", "Full sentence label"],
    ["(Toss-Up \u2014 Default) Compact pill label", "Compact pill label"],
    ["(Toss-Up \u2014 Default) Yes", "No"],
    ["(Recommended) Compact pill label", "(Toss-Up \u2014 Default) Full sentence label"],
    ["(Recommended) Compact pill label", "(Toss-Up - Default) Full sentence label"],
    ["(Recommended) Compact pill label", "(Toss-Up) Full sentence label"],
    ["(Toss-Up \u2014 Default) Compact pill label", "(Recommended) Full sentence label"],
  )
  for bad_options in invalid_option_lists:
    assert not single_axis.is_single_axis_modal_ready(question, bad_options), bad_options
    verdict = ask_guard.evaluate_questions(
      [{"question": question, "options": bad_options, "is_multi_select": False}]
    )
    assert verdict.decision == "deny", bad_options

  assert single_axis.MAX_OPTION_LABEL_CHARS == 220
  exact_body = "x" * single_axis.MAX_OPTION_LABEL_CHARS
  for prefix in (single_axis.RECOMMENDED_CANONICAL, single_axis.TOSS_UP_CANONICAL):
    assert single_axis.is_single_axis_modal_ready(question, [f"{prefix}{exact_body}", "Keep"])
  assert not single_axis.is_single_axis_modal_ready(
    question,
    [f"{single_axis.TOSS_UP_CANONICAL}{exact_body}y", "Keep"],
  )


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
