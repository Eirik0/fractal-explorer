"""Unit, structural boundary, and property tests for ask_guard."""

import io
import json
import os
import subprocess
from collections.abc import Sequence
from pathlib import Path
from typing import cast

import pytest
from hypothesis import given, settings, strategies as st

import ask_guard


REPO_ROOT = Path(__file__).resolve().parents[4]


def _decode_decision(raw_json: str) -> dict[str, str]:
  return cast("dict[str, str]", ask_guard.decode_json_value(raw_json))


def test_allows_clean_atomic_single_question_and_technical_syntax_edge_cases() -> None:
  valid_questions: tuple[dict[str, object], ...] = (
    {
      "question": (
        "Which Stage-2 ARBITER_SCHEMA contract should arbiter.py enforce for needs_decision items?"
      ),
      "options": [
        "(Recommended) Unified options schema in arbiter.py (read_file <= 6; zero duplicate keys)",
        "Flat Stage-2 schema in arbiter.py (read_file <= 2; main-agent trade-off slicing)",
      ],
      "is_multi_select": False,
    },
    {
      "question": (
        "How should `Result<T, E>?` and `?expand=1` fallback URLs handle optional `foo?: number` "
        "fields?"
      ),
      "options": [
        "(Recommended \u2014 Lean & zero-noise) Parse options strictly with paren-aware matching",
        "Keep legacy fallback (not recommended)",
        "inherit",
        "flash",
      ],
    },
    {
      "question": "How should polymorphic option objects from host wrappers be handled?",
      "options": [
        {"id": "a", "text": "(Recommended) Parse both string options and text/label mappings"},
        {"id": "b", "label": "Support string options only (recommended only for minimal mocks)"},
      ],
    },
    {
      "question": (
        "Should O(1) vs O(2) lookups, f(a) vs g(b) calls, or arr[1] vs arr[2] slices tolerate "
        "1.0 to 2.0 ULP drift in part 10 and part 2?"
      ),
      "options": [
        "(Recommended) Inspect Windows PE, Linux ELF, and macOS Mach-O binaries at 1.0 ULP",
        "Inspect unstripped Wasm, Linux ELF, and macOS Mach-O binaries at 2.0 ULP",
        "State why (Recommended) wins without triggering leading-tag checks",
      ],
    },
    {
      "question": (
        "How should (Phase 1) open framing and (Phase 2) commitment separate (Axis A) from "
        "(Axis B)?"
      ),
      "options": [
        "(Recommended) Route open frames to Phase 1. Keep single-axis modals in Phase 2.",
        "Validate ((0, 1) and (1, 2)) bounds inside map_point(x, a) and map_offset(y, b)",
      ],
    },
    {
      "question": "Should destructive resets confirm intent before clearing cached state?",
      "options": [
        "(Recommended) Require confirmation before clearing state",
        "Reset immediately with undo history",
      ],
    },
  )
  for q_item in valid_questions:
    decision = ask_guard.evaluate_questions([q_item])
    assert decision.decision == "allow", decision.reason


def test_denies_multi_question_batches_and_multi_select_modals() -> None:
  q1: dict[str, object] = {
    "question": "How should we branch at the tip of style-guide-roadmap?",
    "options": ["(Recommended) Append commits directly", "Create a stacked child branch"],
  }
  q2: dict[str, object] = {
    "question": "Which review cadence should we run across the commits?",
    "options": ["(Recommended) Holistic end-of-branch review", "Step review per commit"],
  }
  batched = ask_guard.evaluate_questions([q1, q2])
  assert batched.decision == "deny"
  assert "RETRY REQUIRED" in batched.reason
  assert "received 2 questions" in batched.reason

  assert ask_guard.evaluate_questions([]).decision == "deny"

  for flag_key in ("is_multi_select", "isMultiSelect", "multiSelect", "allowMultiple"):
    multi = ask_guard.evaluate_questions([{**q1, flag_key: True}])
    assert multi.decision == "deny"
    assert "Multi-select" in multi.reason


def test_denies_compound_interrogatives_paired_markers_semicolons_and_matrices() -> None:
  invalid_cases: tuple[tuple[dict[str, object], str], ...] = (
    (
      {
        "question": (
          "Where should TypeScript static rules live? And should static factory methods be allowed?"
        ),
        "options": ["(Recommended) Move to class-encapsulation", "Keep in identifier-case"],
      },
      "multiple '?'",
    ),
    (
      {
        "question": "How should we handle (1) commit squashing and (2) stratum terminology?",
        "options": [
          "(Recommended) Squash commits and simplify headings",
          "Keep commits and headings",
        ],
      },
      "'(1)' / '(2)'",
    ),
    (
      {
        "question": "In part 10, how should Part 1 headers and Part 2 trailers be framed?",
        "options": [
          "(Recommended) Parse headers and trailers in one pass",
          "Parse trailers lazily",
        ],
      },
      "'part 1' / 'part 2'",
    ),
    (
      {
        "question": "Which layout should the skill adopt?",
        "options": [
          "(Recommended) [1] Inline protocol and [2] inline adapter",
          "Separate protocol from adapter",
        ],
      },
      "'[1]' / '[2]'",
    ),
    (
      {
        "question": "How should baseline entries be cleaned up?",
        "options": [
          "(Recommended) Fix stepdown; delete baseline; bump version",
          "Keep baseline as-is",
        ],
      },
      "semicolon-chained clauses in option 1",
    ),
    (
      {
        "question": "Which option should we choose?",
        "options": [
          "(Recommended) Adopt strict schema \u2014 or should we defer?",
          "Keep flat schema",
        ],
      },
      "Option 1 contains an embedded '?'",
    ),
    (
      {
        "question": "How should upfront review cadence and diff walkthrough artifacts work?",
        "options": [
          "(Recommended) Default holistic review + on-demand walkthrough artifact",
          "Default holistic review + automatic walkthrough artifact",
          "Upfront cadence modal + on-demand walkthrough artifact",
          "Upfront cadence modal + automatic walkthrough artifact",
        ],
      },
      "2x2 Cartesian option matrices",
    ),
  )
  for item, expected_substr in invalid_cases:
    result = ask_guard.evaluate_questions([item])
    assert result.decision == "deny"
    assert expected_substr in result.reason
    assert result.reason.startswith("RETRY REQUIRED")


def test_denies_option_prefix_uniqueness_triviality_and_length_violations() -> None:
  invalid_cases: tuple[tuple[dict[str, object], str], ...] = (
    (
      {
        "question": "Which parser should Stage 0 use for Python files?",
        "options": ["Use stdlib ast.parse on blobs", "Use single-pass diff regexes"],
      },
      "Prefix options[0] with '(Recommended) '",
    ),
    (
      {
        "question": "Which parser should Stage 0 use for Python files?",
        "options": ["(Recommended) Use stdlib ast.parse", "(Recommended) Use diff regexes"],
      },
      "Only options[0]",
    ),
    (
      {
        "question": "Which parser should Stage 0 use for Python files?",
        "options": ["(Recommended) Use stdlib ast.parse", "Other (specify in chat)"],
      },
      "Omit manual 'Other'",
    ),
    (
      {
        "question": "Should we push this branch to origin right now?",
        "options": ["(Recommended) Yes", "No"],
      },
      "Yes/No",
    ),
    (
      {
        "question": "Which parser should Stage 0 use for Python files?",
        "options": ["(Recommended) Use stdlib ast.parse", "Use stdlib ast.parse"],
      },
      "distinct",
    ),
    (
      {
        "question": "Multi-line\nquestion header?",
        "options": ["(Recommended) Option A", "Option B"],
      },
      "single-line",
    ),
    (
      {
        "question": "Which parser should Stage 0 use for Python files?",
        "options": ["(Recommended) " + ("x" * 235), "Option B"],
      },
      "<= 240 chars",
    ),
    (
      {
        "question": "Q" * 265 + "?",
        "options": ["(Recommended) Option A", "Option B"],
      },
      "between 12 and 260 chars",
    ),
    (
      {
        "question": "How would you like to proceed with these fixes?",
        "options": ["(Recommended) Apply fixes now", "Wait for review"],
      },
      "meta 'what next / how to proceed / confirm'",
    ),
    (
      {
        "question": "Confirm that this module split looks right?",
        "options": ["(Recommended) Keep split", "Merge back together"],
      },
      "meta 'what next / how to proceed / confirm'",
    ),
  )
  for item, expected_substr in invalid_cases:
    result = ask_guard.evaluate_questions([item])
    assert result.decision == "deny"
    assert expected_substr in result.reason
    if expected_substr in {"Yes/No", "meta 'what next / how to proceed / confirm'"}:
      assert result.reason.startswith("DO NOT RE-CALL ask_question:")
      assert "RETRY REQUIRED" not in result.reason
    else:
      assert result.reason.startswith("RETRY REQUIRED")


@pytest.mark.live_repo
def test_run_hook_is_exception_total_utf8_safe_and_wired_in_hooks_json(
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  non_ask_out = io.StringIO()
  exit_code_other = ask_guard.run_hook(
    io.StringIO(
      json.dumps({"toolCall": {"name": "run_command", "args": {"CommandLine": "git status"}}})
    ),
    non_ask_out,
  )
  assert exit_code_other == 0
  assert _decode_decision(non_ask_out.getvalue())["decision"] == "allow"

  bad_payload = {
    "hookEventName": "PreToolUse",
    "toolCall": {
      "name": "ask_question",
      "args": {
        "questions": [
          {
            "question": "Decision 1 (\u2014 \u0394LoC \u00b15 \U0001f980): First?",
            "options": ["(Recommended) Alpha", "Beta"],
          },
          {
            "question": "Decision 2: Second?",
            "options": ["(Recommended) Gamma", "Delta"],
          },
        ]
      },
    },
  }

  hooks_path = REPO_ROOT / ".agents" / "hooks.json"
  hooks_raw = cast(
    "dict[str, object]", ask_guard.decode_json_value(hooks_path.read_text(encoding="utf-8"))
  )
  guard_config = cast("dict[str, object]", hooks_raw["ask-question-guard"])
  pre_list = cast("list[dict[str, object]]", guard_config["PreToolUse"])
  assert pre_list[0]["matcher"] == "ask_question"
  hook_entries = cast("list[dict[str, object]]", pre_list[0]["hooks"])
  command = str(hook_entries[0]["command"])

  shell_command = ["cmd", "/c", command] if os.name == "nt" else ["sh", "-c", command]
  process = subprocess.run(
    shell_command,
    cwd=str(hooks_path.parent),
    env={**os.environ, "PYTHONUTF8": "0"},
    input=json.dumps(bad_payload, ensure_ascii=False).encode("utf-8"),
    capture_output=True,
    check=False,
  )
  assert process.returncode == 0, process.stderr.decode("utf-8", errors="replace")
  parsed_out = _decode_decision(process.stdout.decode("ascii"))
  assert parsed_out["decision"] == "deny"
  assert "received 2 questions" in parsed_out["reason"]

  def raise_runtime_error(_q: Sequence[object]) -> ask_guard.GuardDecision:
    message = "unexpected schema fault"
    raise RuntimeError(message)

  monkeypatch.setattr(ask_guard, "evaluate_questions", raise_runtime_error)
  error_out = io.StringIO()
  assert ask_guard.run_hook(io.StringIO(json.dumps(bad_payload)), error_out) == 0
  assert _decode_decision(error_out.getvalue())["decision"] == "allow"


@settings(max_examples=40)
@given(
  question=st.text(max_size=280),
  option_a=st.text(max_size=140),
  option_b=st.text(max_size=140),
)
def test_evaluate_questions_is_exception_total_over_arbitrary_question_and_option_strings(
  question: str,
  option_a: str,
  option_b: str,
) -> None:
  verdict = ask_guard.evaluate_questions([{"question": question, "options": [option_a, option_b]}])
  assert verdict.decision in {"allow", "deny"}
