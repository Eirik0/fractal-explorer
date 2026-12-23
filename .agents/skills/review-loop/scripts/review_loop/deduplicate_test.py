"""Tests for spatial/symbol overlap and shared defect-token finding fusion."""

from collections.abc import Mapping
from pathlib import Path
from typing import cast

from review_loop.deduplicate import aggregate_findings, merge_promoted_auto_fixes
from review_loop.rubric import LensSpec


LENSES = [
  LensSpec(
    "systems-concurrency-math", "Lens [systems-concurrency-math]: Systems", "Focus 1", "Rubric 1"
  ),
  LensSpec(
    "core-correctness-and-verification",
    "Lens [core-correctness-and-verification]: Core",
    "Focus 2",
    "Rubric 2",
  ),
  LensSpec("ci-build-packaging", "Lens [ci-build-packaging]: CI", "Focus 3", "Rubric 3"),
]


def test_merges_paraphrased_cross_lens_duplicates_and_escalates_coherently() -> None:
  results: list[Mapping[str, object]] = [
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "medium",
          "file": "./crates/app_server/src/render/renderer.rs:215",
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
          "file": "crates/app_server/src/render/renderer.rs",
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

  assert auto_fix == []
  assert len(needs_decision) == 1
  merged = needs_decision[0]
  assert merged["severity"] == "high"
  assert merged["reviewers"] == [
    "Lens [systems-concurrency-math]: Systems",
    "Lens [core-correctness-and-verification]: Core",
  ]
  assert merged["line_start"] == 212
  assert merged["line_end"] == 228
  assert "ViewportState" in str(merged["recommendation"])
  assert len(cast("list[str]", merged["alternatives"])) == 1


def test_preserves_distinct_defects_co_located_in_same_function() -> None:
  results: list[Mapping[str, object]] = [
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "high",
          "file": "crates/app_server/src/main.rs",
          "line_start": 95,
          "line_end": 108,
          "symbol": "stream_frames",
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
          "file": "crates/app_server/src/main.rs",
          "line_start": 94,
          "line_end": 96,
          "symbol": "stream_frames",
          "title": "Doc comment restates function signature verbatim",
          "reachability": "Static code readability",
          "why": "Violates comment hygiene rule in AGENTS.md.",
          "recommendation": "Delete the redundant signature-restating comment.",
        }
      ]
    },
  ]

  auto_fix, needs_decision = aggregate_findings(LENSES, results)

  assert needs_decision == []
  assert len(auto_fix) == 2
  assert auto_fix[0]["severity"] == "high"
  assert auto_fix[1]["severity"] == "low"


def test_normalizes_windows_absolute_paths_without_drive_letter_truncation(tmp_path: Path) -> None:
  repo = tmp_path.resolve()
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

  assert needs_decision == []
  assert len(auto_fix) == 1
  assert auto_fix[0]["file"] == "src/main.ts"


def test_same_file_containment_clusters_empty_symbol_multi_hunk_duplicates_only() -> None:
  ci_results: list[Mapping[str, object]] = [
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "medium",
          "file": ".github/ci.toml",
          "line_start": 18,
          "line_end": 24,
          "symbol": "",
          "title": "Missing target trigger in check-tarski job",
          "reachability": "PR modifying tarski config skips CI job",
          "why": "Path triggers omit tarski manifest updates across job blocks.",
          "recommendation": "Add tarski manifest target dependency trigger.",
        }
      ]
    },
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "medium",
          "file": ".github/ci.toml",
          "line_start": 94,
          "line_end": 102,
          "symbol": "",
          "title": "Check-tarski job omits tarski manifest trigger",
          "reachability": "PR touching tarski manifest skips verification",
          "why": "Job blocks omit tarski manifest trigger paths.",
          "recommendation": "Add tarski manifest trigger dependency.",
        }
      ]
    },
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "low",
          "file": ".github/ci.toml",
          "line_start": 165,
          "line_end": 170,
          "symbol": "",
          "title": "Tarski manifest trigger missing from job blocks",
          "reachability": "PR changing tarski manifest",
          "why": "Trigger paths omit tarski manifest dependency.",
          "recommendation": "Include tarski manifest trigger.",
        }
      ]
    },
  ]

  ci_auto, ci_decisions = aggregate_findings(LENSES, ci_results)
  assert ci_decisions == []
  assert len(ci_auto) == 1
  assert len(cast("list[str]", ci_auto[0]["reviewers"])) == 3

  distinct_symbol_results: list[Mapping[str, object]] = [
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "high",
          "file": "crates/app_core/src/math.rs",
          "line_start": 12,
          "line_end": 20,
          "symbol": "foo",
          "title": "Unbounded iteration loop skips overflow guard",
          "reachability": "Zoom past float floor in foo",
          "why": "Iteration loop misses explicit overflow guard check.",
          "recommendation": "Add checked overflow guard before loop step.",
        }
      ]
    },
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "high",
          "file": "crates/app_core/src/math.rs",
          "line_start": 92,
          "line_end": 100,
          "symbol": "bar",
          "title": "Iteration loop omits overflow guard check",
          "reachability": "Zoom past float floor in bar",
          "why": "Unbounded iteration loop misses checked overflow guard.",
          "recommendation": "Add checked overflow guard before loop step.",
        }
      ]
    },
    {"findings": []},
  ]

  symbol_auto, symbol_decisions = aggregate_findings(LENSES, distinct_symbol_results)
  assert symbol_decisions == []
  assert len(symbol_auto) == 2
  assert {item["symbol"] for item in symbol_auto} == {"foo", "bar"}

  # Empty-symbol finding in Lens 0 must never bridge distinct non-empty symbols in Lens 1 & Lens 2.
  bridged_results: list[Mapping[str, object]] = [
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "high",
          "file": "crates/app_core/src/math.rs",
          "line_start": 1,
          "line_end": 120,
          "symbol": "",
          "title": "Iteration loops omit checked overflow guard across file",
          "reachability": "Zoom past float floor",
          "why": "Unbounded iteration loop misses checked overflow guard.",
          "recommendation": "Add checked overflow guard before loop step.",
        }
      ]
    },
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "high",
          "file": "crates/app_core/src/math.rs",
          "line_start": 12,
          "line_end": 20,
          "symbol": "foo",
          "title": "Unbounded iteration loop skips overflow guard",
          "reachability": "Zoom past float floor in foo",
          "why": "Iteration loop misses explicit overflow guard check.",
          "recommendation": "Add checked overflow guard before loop step.",
        }
      ]
    },
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "high",
          "file": "crates/app_core/src/math.rs",
          "line_start": 92,
          "line_end": 100,
          "symbol": "bar",
          "title": "Iteration loop omits overflow guard check",
          "reachability": "Zoom past float floor in bar",
          "why": "Unbounded iteration loop misses checked overflow guard.",
          "recommendation": "Add checked overflow guard before loop step.",
        }
      ]
    },
  ]
  bridged_auto, bridged_decisions = aggregate_findings(LENSES, bridged_results)
  assert bridged_decisions == []
  assert len(bridged_auto) == 2
  assert {item["symbol"] for item in bridged_auto} == {"foo", "bar"}


def test_empty_symbol_direct_match_cannot_bridge_distinct_symbols() -> None:
  # Even when Lens 0's empty-symbol finding directly matches `bar` (same lines or title),
  # once Lens 0 merges into `foo` via defect-token containment it must never pull `bar` in.
  for bridge_start, bridge_end, bridge_title in (
    (92, 100, "Iteration loops omit checked overflow guard across file"),
    (1, 120, "Iteration loop omits overflow guard check"),
  ):
    results: list[Mapping[str, object]] = [
      {
        "findings": [
          {
            "disposition": "auto_fix",
            "severity": "high",
            "file": "crates/app_core/src/math.rs",
            "line_start": bridge_start,
            "line_end": bridge_end,
            "symbol": "",
            "title": bridge_title,
            "reachability": "Zoom past float floor",
            "why": "Unbounded iteration loop misses checked overflow guard.",
            "recommendation": "Add checked overflow guard before loop step.",
          }
        ]
      },
      {
        "findings": [
          {
            "disposition": "auto_fix",
            "severity": "high",
            "file": "crates/app_core/src/math.rs",
            "line_start": 12,
            "line_end": 20,
            "symbol": "foo",
            "title": "Unbounded iteration loop skips overflow guard",
            "reachability": "Zoom past float floor in foo",
            "why": "Iteration loop misses explicit overflow guard check.",
            "recommendation": "Add checked overflow guard before loop step.",
          }
        ]
      },
      {
        "findings": [
          {
            "disposition": "auto_fix",
            "severity": "high",
            "file": "crates/app_core/src/math.rs",
            "line_start": 92,
            "line_end": 100,
            "symbol": "bar",
            "title": "Iteration loop omits overflow guard check",
            "reachability": "Zoom past float floor in bar",
            "why": "Unbounded iteration loop misses checked overflow guard.",
            "recommendation": "Add checked overflow guard before loop step.",
          }
        ]
      },
    ]
    auto_items, decisions = aggregate_findings(LENSES, results)
    assert decisions == []
    assert len(auto_items) == 2
    assert {item["symbol"] for item in auto_items} == {"foo", "bar"}


def test_preserves_same_lens_and_adjacent_symbols_while_fusing_helper_and_macro() -> None:
  # 1. Two distinct findings emitted by the SAME reviewer on the same symbol never collapse.
  same_lens_results: list[Mapping[str, object]] = [
    {"findings": []},
    {"findings": []},
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "high",
          "file": ".github/ci.toml",
          "line_start": 412,
          "line_end": 428,
          "symbol": "check-deep",
          "title": "check-deep shares stable rust-cache key across nightly Miri target artifacts",
          "reachability": "CI check-deep cache restore",
          "why": "Nightly Miri writes incompatible target cache artifacts under stable key.",
          "recommendation": "Disable rust-cache or key by nightly toolchain in check-deep.",
        },
        {
          "disposition": "needs_decision",
          "severity": "medium",
          "file": ".github/ci.toml",
          "line_start": 414,
          "line_end": 430,
          "symbol": "check-deep",
          "title": "check-deep runs only on x86_64 ubuntu, skipping aarch64 NEON deep tests",
          "reachability": "PR touching neon.rs",
          "why": "NEON kernel deep tests never execute on ARM runners.",
          "recommendation": "(Recommended) Add macOS ARM leg for release deep-tests.",
          "alternatives": ["Keep x86_64-only check-deep job"],
        },
      ]
    },
  ]
  same_lens_auto, same_lens_decisions = aggregate_findings(LENSES, same_lens_results)
  assert len(same_lens_auto) == 1
  assert len(same_lens_decisions) == 1

  # 2. Adjacent distinct functions (gap == 2) with 1 shared word never merge across lenses.
  adjacent_distinct: list[Mapping[str, object]] = [
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "medium",
          "file": "crates/app_state/src/codec.rs",
          "line_start": 40,
          "line_end": 48,
          "symbol": "parse_header",
          "title": "Unchecked byte slice indexing in header version check",
          "reachability": "Short frame header buffer",
          "why": "Slices buffer before length guard.",
          "recommendation": "Check buffer length before reading header bytes.",
        }
      ]
    },
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "medium",
          "file": "crates/app_state/src/codec.rs",
          "line_start": 50,
          "line_end": 58,
          "symbol": "parse_body",
          "title": "Silent fallback zeroes corrupted tile stride buffer",
          "reachability": "Malformed tile payload",
          "why": "Masks internal stride invariant failure.",
          "recommendation": "Assert tile stride buffer invariant.",
        }
      ]
    },
    {"findings": []},
  ]
  adj_auto, _ = aggregate_findings(LENSES, adjacent_distinct)
  assert len(adj_auto) == 2

  # 3. Cross-lens caller vs. private helper on overlapping span (>= 60% shared title tokens) fuse.
  caller_helper: list[Mapping[str, object]] = [
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "medium",
          "file": "web-ui/src/core_worker/overlay_view.ts",
          "line_start": 168,
          "line_end": 176,
          "symbol": "OverlayView.#computeLayerVisibility",
          "title": "Zero-segment trail rings keep worker rAF and full-canvas clearRect spinning",
          "reachability": "Idle cursor with empty trail ring",
          "why": "Visibility check treats 0-segment ring as active.",
          "recommendation": "Require ring.count > 1 before marking trail layer active.",
        }
      ]
    },
    {
      "findings": [
        {
          "disposition": "auto_fix",
          "severity": "medium",
          "file": "web-ui/src/core_worker/overlay_view.ts",
          "line_start": 144,
          "line_end": 173,
          "symbol": "OverlayView.render",
          "title": "Zero-segment cursor trail rings keep Worker rAF and clearRect spinning",
          "reachability": "Idle cursor after render pass",
          "why": "Caller schedules rAF loop while empty ring stays non-null.",
          "recommendation": "Skip rAF scheduling when trail rings contain fewer than 2 points.",
        }
      ]
    },
    {"findings": []},
  ]
  caller_helper_auto, _ = aggregate_findings(LENSES, caller_helper)
  assert len(caller_helper_auto) == 1
  assert len(cast("list[str]", caller_helper_auto[0]["reviewers"])) == 2

  # 4. Promoted Macro M* auto_fix (symbol="") fuses into matching tactical A* while preserving span.
  surviving = [
    {
      "disposition": "auto_fix",
      "severity": "medium",
      "file": "crates/app_engine/src/kernels.rs",
      "line_start": 21,
      "line_end": 27,
      "symbol": "AppKernel::escape_steps",
      "title": "Delete zero-production-caller AppKernel::escape_steps export",
      "reachability": "Dead public method",
      "why": "Only unit tests call AppKernel::escape_steps.",
      "recommendation": "Delete AppKernel::escape_steps.",
      "reviewers": ["Lens [subtractive-simplification]"],
    }
  ]
  promoted = [
    {
      "disposition": "auto_fix",
      "severity": "medium",
      "file": "crates/app_engine/src/kernels.rs",
      "line_start": 1,
      "line_end": 1,
      "symbol": "",
      "title": "Zero-prod-caller AppKernel::escape_steps public method splits dispatch authority",
      "reachability": "",
      "why": "Zero production callers outside unit tests; duplicates KernelDispatch authority.",
      "recommendation": "Remove AppKernel::escape_steps and route tests through KernelDispatch.",
      "reviewers": ["Chief-Architect Arbiter", "Macro Critic"],
    }
  ]
  merged_prom = merge_promoted_auto_fixes(
    surviving,
    [
      *promoted,
      {
        "disposition": "auto_fix",
        "severity": "high",
        "file": "crates/app_engine/src/scheduler.rs",
        "line_start": 1,
        "line_end": 1,
        "symbol": "",
        "title": "Critical scheduler deadlock on shutdown",
        "reachability": "",
        "why": "High-severity promoted item must sort ahead of medium items.",
        "recommendation": "Drop worker handles before closing channel.",
        "reviewers": ["Chief-Architect Arbiter", "Macro Critic"],
      },
    ],
  )
  assert len(merged_prom) == 2
  assert merged_prom[0]["file"] == "crates/app_engine/src/scheduler.rs"
  assert merged_prom[1]["symbol"] == "AppKernel::escape_steps"
  assert merged_prom[1]["line_start"] == 21
  assert merged_prom[1]["line_end"] == 27
  assert merged_prom[1]["reachability"] == "Dead public method"
  assert (
    merged_prom[1]["recommendation"]
    == "Remove AppKernel::escape_steps and route tests through KernelDispatch."
  )
  assert merged_prom[1]["reviewers"] == [
    "Lens [subtractive-simplification]",
    "Chief-Architect Arbiter",
    "Macro Critic",
  ]
