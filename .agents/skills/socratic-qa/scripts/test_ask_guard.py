"""Unit tests for the zero-regex PreToolUse ask_question guardrail hook."""

from __future__ import annotations

import io
import json
import os
import subprocess
import unittest
from pathlib import Path
from typing import cast
from unittest.mock import patch

import ask_guard


REPO_ROOT = Path(__file__).resolve().parents[4]


class TestAskGuard(unittest.TestCase):
  def test_allows_clean_atomic_single_question_and_code_or_operator_question_marks(self) -> None:
    valid_questions = [
      {
        "question": "Which Stage-2 ARBITER_SCHEMA contract should arbiter.py enforce for needs_decision items?",
        "options": [
          "(Recommended) Schema-enforced flat Brief Packet in arbiter.py (read_file <= 6)",
          "Leaner Stage-2 schema in arbiter.py (read_file <= 2) with main-agent slicing",
        ],
        "is_multi_select": False,
      },
      {
        "question": "How should `Result<T, E>?` and `?expand=1` fallback URLs handle optional `foo?: number` fields?",
        "options": [
          "(Recommended \u2014 Lean & zero-noise) Parse options strictly with paren-aware prefix matching",
          "Keep legacy fallback (not recommended)",
          "inherit",
          "flash",
        ],
      },
      {
        "question": "How should polymorphic option objects from host wrappers be handled?",
        "options": [
          {"id": "a", "text": "(Recommended) Parse both string options and text/label mappings"},
          {"id": "b", "label": "Support string options only"},
        ],
      },
    ]
    for q_item in valid_questions:
      with self.subTest(question=q_item["question"]):
        decision = ask_guard.evaluate_questions([q_item])
        self.assertEqual(decision.decision, "allow", decision.reason)

  def test_denies_multi_question_batches_and_multi_select_modals(self) -> None:
    q1 = {
      "question": "How should we branch at the tip of style-guide-roadmap?",
      "options": ["(Recommended) Append commits directly", "Create a stacked child branch"],
    }
    q2 = {
      "question": "Which review cadence should we run across the commits?",
      "options": ["(Recommended) Holistic end-of-branch review", "Step review per commit"],
    }
    batched = ask_guard.evaluate_questions([q1, q2])
    self.assertEqual(batched.decision, "deny")
    self.assertIn("RETRY REQUIRED via ask_question", batched.reason)
    self.assertIn("received 2 questions", batched.reason)

    empty = ask_guard.evaluate_questions([])
    self.assertEqual(empty.decision, "deny")

    for flag_key in ("is_multi_select", "isMultiSelect", "multiSelect", "allowMultiple"):
      with self.subTest(flag_key=flag_key):
        multi = ask_guard.evaluate_questions([{**q1, flag_key: True}])
        self.assertEqual(multi.decision, "deny")
        self.assertIn("Multi-select", multi.reason)

  def test_denies_compound_interrogatives_and_bundled_part_markers(self) -> None:
    double_q = ask_guard.evaluate_questions(
      [
        {
          "question": "Where should TypeScript static rules live? And should static factory methods be allowed?",
          "options": ["(Recommended) Move to class-encapsulation", "Keep in identifier-case"],
        }
      ]
    )
    self.assertEqual(double_q.decision, "deny")
    self.assertIn("multiple '?'", double_q.reason)

    bundled_parts = ask_guard.evaluate_questions(
      [
        {
          "question": "How should we handle (1) commit squashing and (2) stratum terminology in docs?",
          "options": ["(Recommended) Squash commits and simplify headings", "Keep commits and headings"],
        }
      ]
    )
    self.assertEqual(bundled_parts.decision, "deny")
    self.assertIn("'(1)' / '(2)'", bundled_parts.reason)

  def test_denies_missing_recommended_prefix_duplicates_other_yes_no_and_bounds(self) -> None:
    invalid_cases = [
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
          "options": ["(Recommended) " + ("x" * 370), "Option B"],
        },
        "<= 360 chars",
      ),
    ]
    for item, expected_substr in invalid_cases:
      with self.subTest(expected_substr=expected_substr):
        res = ask_guard.evaluate_questions([item])
        self.assertEqual(res.decision, "deny")
        self.assertIn(expected_substr, res.reason)

  def test_run_hook_is_exception_total_utf8_safe_and_wired_in_hooks_json(self) -> None:
    non_ask_out = io.StringIO()
    rc_other = ask_guard.run_hook(
      io.StringIO(json.dumps({"toolCall": {"name": "run_command", "args": {"CommandLine": "git status"}}})),
      non_ask_out,
    )
    self.assertEqual(rc_other, 0)
    self.assertEqual(cast("dict[str, str]", json.loads(non_ask_out.getvalue()))["decision"], "allow")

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
    err_out = io.StringIO()
    with patch.object(ask_guard, "evaluate_questions", side_effect=RuntimeError("unexpected schema fault")):
      err_rc = ask_guard.run_hook(io.StringIO(json.dumps(bad_payload)), err_out)
    self.assertEqual(err_rc, 0)
    self.assertEqual(cast("dict[str, str]", json.loads(err_out.getvalue()))["decision"], "allow")

    hooks_path = REPO_ROOT / ".agents" / "hooks.json"
    hooks_raw = cast("dict[str, object]", json.loads(hooks_path.read_text(encoding="utf-8")))
    guard_cfg = cast("dict[str, object]", hooks_raw["ask-question-guard"])
    pre_list = cast("list[dict[str, object]]", guard_cfg["PreToolUse"])
    self.assertEqual(pre_list[0]["matcher"], "ask_question")
    hook_entries = cast("list[dict[str, object]]", pre_list[0]["hooks"])
    command = str(hook_entries[0]["command"])

    shell_cmd = ["cmd", "/c", command] if os.name == "nt" else ["sh", "-c", command]
    env_cp1252 = {**os.environ, "PYTHONUTF8": "0"}
    proc = subprocess.run(  # noqa: S603
      shell_cmd,
      cwd=str(hooks_path.parent),
      env=env_cp1252,
      input=json.dumps(bad_payload, ensure_ascii=False).encode("utf-8"),
      capture_output=True,
      check=False,
    )
    self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", errors="replace"))
    parsed_out = cast("dict[str, str]", json.loads(proc.stdout.decode("ascii")))
    self.assertEqual(parsed_out["decision"], "deny")
    self.assertIn("received 2 questions", parsed_out["reason"])
