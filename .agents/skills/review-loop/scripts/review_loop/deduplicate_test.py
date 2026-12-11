"""Tests for spatial/symbol overlap and shared defect-token finding fusion."""

import tempfile
import unittest
from collections.abc import Mapping
from pathlib import Path
from typing import cast

from review_loop.deduplicate import aggregate_findings
from review_loop.rubric import LensSpec


LENSES = [
  LensSpec("systems-concurrency-math", "Lens [systems-concurrency-math]: Systems", "Focus 1", "Rubric 1"),
  LensSpec("simplification-architecture", "Lens [simplification-architecture]: Simplification", "Focus 2", "Rubric 2"),
  LensSpec("idioms-tests-docs", "Lens [idioms-tests-docs]: Idioms", "Focus 3", "Rubric 3"),
]


class TestDeduplicate(unittest.TestCase):
  def test_merges_paraphrased_cross_lens_duplicates_and_escalates_coherently(self) -> None:
    results: list[Mapping[str, object]] = [
      {
        "findings": [
          {
            "disposition": "auto_fix",
            "severity": "medium",
            "file": "./crates/fractal_server/src/render/renderer.rs:215",
            "line_start": 225,
            "line_end": 212,
            "symbol": "Renderer::apply_command",
            "title": "Split-brain width shadowed inside apply_command",
            "reachability": "Resize command from Viewport",
            "why": "Duplicates image.size() width tracking.",
            "recommendation": "Delete shadowed width field.",
          }
        ]
      },
      {
        "findings": [
          {
            "disposition": "needs_decision",
            "severity": "high",
            "file": "crates/fractal_server/src/render/renderer.rs",
            "line_start": 214,
            "line_end": 228,
            "symbol": "apply_command",
            "title": "Redundant width field and resize comparison",
            "reachability": "Triggered on browser window resize via Viewport -> Resize wire message",
            "why": "SafeImage already stores authoritative width and height.",
            "recommendation": "(Recommended) Query SafeImage::size() directly on ViewportState.",
            "alternatives": ["Keep cached Size<u32> only if SafeImage drops dimensions"],
          }
        ]
      },
      {"findings": []},
    ]

    auto_fix, needs_decision = aggregate_findings(LENSES, results)

    self.assertEqual(auto_fix, [])
    self.assertEqual(len(needs_decision), 1)
    merged = needs_decision[0]
    self.assertEqual(merged["severity"], "high")
    self.assertEqual(
      merged["reviewers"],
      [
        "Lens [systems-concurrency-math]: Systems",
        "Lens [simplification-architecture]: Simplification",
      ],
    )
    self.assertEqual(merged["line_start"], 212)
    self.assertEqual(merged["line_end"], 228)
    self.assertIn("ViewportState", str(merged["recommendation"]))
    self.assertEqual(len(cast("list[str]", merged["alternatives"])), 1)

  def test_preserves_distinct_defects_co_located_in_same_function(self) -> None:
    results: list[Mapping[str, object]] = [
      {
        "findings": [
          {
            "disposition": "auto_fix",
            "severity": "high",
            "file": "crates/fractal_server/src/main.rs",
            "line_start": 95,
            "line_end": 108,
            "symbol": "stream_fractal",
            "title": "Session handoff race pauses newly connected client",
            "reachability": "Opening a second browser tab while first tab closes",
            "why": "Unconditional pause cancels the active client's render.",
            "recommendation": "Check is_active_client before calling renderer.pause().",
          }
        ]
      },
      {"findings": []},
      {
        "findings": [
          {
            "disposition": "auto_fix",
            "severity": "low",
            "file": "crates/fractal_server/src/main.rs",
            "line_start": 94,
            "line_end": 96,
            "symbol": "stream_fractal",
            "title": "Doc comment restates function signature verbatim",
            "reachability": "Static code readability",
            "why": "Violates comment hygiene rule in AGENTS.md.",
            "recommendation": "Delete the redundant signature-restating comment.",
          }
        ]
      },
    ]

    auto_fix, needs_decision = aggregate_findings(LENSES, results)

    self.assertEqual(needs_decision, [])
    self.assertEqual(len(auto_fix), 2)
    self.assertEqual(auto_fix[0]["severity"], "high")
    self.assertEqual(auto_fix[1]["severity"], "low")

  def test_normalizes_windows_absolute_paths_without_drive_letter_truncation(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp).resolve()
      win_file = f"{str(repo).replace('/', '\\')}\\src\\main.ts:42:5"
      results: list[Mapping[str, object]] = [
        {
          "findings": [
            {
              "disposition": "auto_fix",
              "severity": "medium",
              "file": win_file,
              "line_start": 40,
              "line_end": 44,
              "symbol": "mountControls_",
              "title": "Redundant event listener bind inside mountControls_",
              "reachability": "Page startup",
              "why": "Duplicates initialization listener.",
              "recommendation": "Bind listener once.",
            }
          ]
        },
        {
          "findings": [
            {
              "disposition": "auto_fix",
              "severity": "medium",
              "file": "./src/main.ts",
              "line_start": 41,
              "line_end": 45,
              "symbol": "mountControls_",
              "title": "Duplicate listener registration in mountControls_",
              "reachability": "Initial boot",
              "why": "Binds the same listener twice.",
              "recommendation": "Remove duplicate listener.",
            }
          ]
        },
        {"findings": []},
      ]

      auto_fix, needs_decision = aggregate_findings(LENSES, results, repo_root=repo)

      self.assertEqual(needs_decision, [])
      self.assertEqual(len(auto_fix), 1)
      self.assertEqual(auto_fix[0]["file"], "src/main.ts")
