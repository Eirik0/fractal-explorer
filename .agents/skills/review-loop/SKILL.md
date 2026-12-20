---
name: review-loop
description: >-
  Runs dynamic path-routed parallel adversarial code review via run_workflow using a Stage-0
  zero-truncation structural digest, 2 universal lenses + up to 4 domain specialists, an
  auto-triggered parallel Zero-Base Macro/Trajectory Critic, and a conditional Stage-2
  Chief-Architect Arbiter. Use after just check on risky single-commit changes and end-of-branch
  holistic reviews across multi-commit branches.
---

# Adversarial Dual-Mode Review Loop

This skill runs isolated, read-only `research` reviewers in parallel via `run_workflow` inside a
single three-stage pipeline:

1. **Stage 0 (`digest.py` + `S0` `tools/tarski digest`):** Builds a 100%-coverage, non-truncated
   `Structural & Governance Digest` via compiler-grade `S0` AST parsers (`syn`, `oxc_parser`,
   `ruff_python_parser`, `pulldown-cmark`, `toml`, and `serde_json`, with zero structured-grammar
   regexes): prod/test/config LoC deltas, per-commit rename-vs-edit purity, `pub`/`export` signature
   deltas, `[prod]`/`[test]` import edges, peer boundary constants, aggregate
   `.github/workflows/*.yaml` triggers, active/next `docs/plans/roadmap.md` milestones, non-blocking
   `governance_delta`, deterministic 4-part `review_map`, and a compact `digest_snapshot` for
   stateless Pass-2 delta checks.
2. **Stage 1 (`rubric.py` + `arbiter/macro.py`):** Runs **2 universal tactical lenses**
   (`simplification-architecture` and `idioms-tests-docs`) plus **only the path-matched domain
   specialists** (`systems-concurrency-math`, `ui-layout-css-a11y`, `ci-build-tooling`,
   `linters-agentic-meta`) **in parallel** with an auto-triggered, checklist-free **`Macro Critic`**
   (`macro-architecture-trajectory`) on holistic and structural reviews (`~0 s` marginal macro
   wall-clock latency, skipping localized Round-2 passes and re-engaging in holistic Round 2 only
   when Pass-1 fixes introduce new files/topology changes, `pub`/`export` signatures, or
   suppressions).
3. **Stage 2 (`arbiter/arbitrate.py`, `0 ms` bypass when Stage 1 has `0` findings):** Whenever
   `macro-architecture-trajectory` ran (with Stage 1 findings) or any review pass emitted
   `needs_decision` items (using `model` on `"step"` and `macro_model` on `"holistic"`, with full
   `prior_fixes` and Pass-2 delta visibility in Round 2), runs a single `Chief-Architect Arbiter`
   (`research`) enforcing `S3 Approved Decisions` > `S0` > `Hot-Path Sympathy` (`AGENTS.md` §1 &
   Law 2) > `Single-Authority Minimalism` (Law 3) & `Phase N+1 Trajectory` > `Local DRY/SLAP` to
   veto cross-tier regressions, reclassify `S0..S2`-dominated `D*`/`M*` items into
   `promoted_auto_fixes`, order `needs_decision <= 3` causally under a 4-Gate Materiality Floor with
   schema-validated Decision Brief packets (`resolution_mode` `'open_frame' | 'single_axis_commit'`,
   `question`, `specimen`, unified `options` projecting 1-to-1 `option_tradeoffs` with
   `mechanics`/`pros`/`cons`, `recommendation_sacrifice`, `depends_on`, and automatic downgrade of
   bundled items to `'open_frame'`), and enrich `review_map`.

Pair with `.agents/skills/git-workflow/SKILL.md` and `.agents/skills/socratic-qa/SKILL.md` for
pre-code seam alignment, two-phase `S2 <-> S3` decision resolution, branching, fixup sealing, and
local PR handoff.

## Review Trigger

- **Single-commit risky changes:** Run after `just fix` and `just check` on changes touching
  concurrency, numerical/math, wire-protocol, CI/tooling, custom-linter, public/exported contracts,
  or `>= 4` source-code files, and whenever the user explicitly asks for a review (ask via
  `ask_question` first when a multi-file change is purely mechanical and already proven by
  `just check`).
- **Localized / low-risk edits:** Skip LLM review on localized `<= 3`-file edits and pure
  docs/config commits once `just fix` and `just check` pass cleanly.
- **Multi-commit plans & commit chains (`>= 2` commits):** Default automatically to an
  **end-of-branch holistic review** (`base="origin/main..."`, max `2` rounds) once all planned
  commits are sealed locally under `just check` (ask an upfront cadence `ask_question` only when
  skipping LLM review on a purely mechanical sweep or adding intermediate `"step"` reviews on a
  high-risk concurrency/`unsafe`/numerical chain is genuinely ambiguous).

## Workflow Invocation & Triage

Invoke `run_workflow` only after `just fix` and `just check` pass:

- `Script`:

  ```python
  import sys

  if ".agents/skills/review-loop/scripts" not in sys.path:
    sys.path.insert(0, ".agents/skills/review-loop/scripts")
  import host_bridge

  await host_bridge.run_review_via_uv(globals())
  ```

  _(Runs a thin standard-library orchestration shim in `run_workflow`'s host Python while executing
  `100%` of `review_loop` and `tools` Stage-0/1/2 Python under locked `uv run --locked` Python
  `3.15+`.)_

- `Description`: `"Run fresh-context adversarial review"`

- `Args`:
  - `"base"`:
    - `"HEAD"` (default): diffs `HEAD` vs. live working tree + untracked files (used **before**
      `git commit` on single-commit branches and intermediate step reviews).
    - `"origin/main..."` (or `"<upstream>..."`): diffs `merge-base(<upstream>, HEAD)` vs. live
      working tree + untracked files and injects `## Branch Commit Chain` when `>= 2` commits exist
      (used for whole-branch holistic convergence reviews).
    - `"<A>..<B>"` / `"<A>...<B>"`: explicit committed range (e.g., `"<sha>~1..<sha>"` when
      reviewing individual commits).
  - `"scope"` _(optional)_: `"holistic"` or `"step"`. Auto-defaults to `"step"` (suppressing the
    Macro Critic while still arbitrating any tactical `needs_decision` items on `model`) when
    `prior_fixes` is empty and `base == "HEAD"` with `model in {"flash", "flash_lite"}` or `HEAD`
    already ahead of `origin/main`, and `"holistic"` otherwise. Pass `"scope": "holistic"`
    explicitly when running a holistic tip-commit review with `base="HEAD"` on a branch that already
    has commits ahead of `origin/main`, and pass `"scope": "step"` explicitly only when running an
    `"inherit"`/`"pro"` step check on uncommitted Commit 1 of a multi-commit plan.
  - `"user_goal"`: 1–2 sentences stating **strictly** the user's desired product/UX outcome (never
    list or defend your own chosen implementation mechanics, hooks, scripts, or
    abstractions—reviewers challenge over-engineering as `needs_decision`).
  - `"approved_decisions"` _(optional)_: string or list of concise bullets recording **only**
    architectural/scope choices the user explicitly settled via
    `.agents/skills/socratic-qa/SKILL.md` (in Phase 1 plain-text dialogue or Phase 2
    `ask_question`), recording both chosen and rejected options
    (`"Chosen: X (Rejected: Y — do not re-propose Y)"`) so reviewers never flip-flop across passes
    (never list unapproved agent choices here; `host_bridge.py` attaches verbatim session
    `trajectory(tools=["ask_question"])` answers alongside this ledger).
  - `"prior_fixes"` _(Round 2 only)_: 1–3 sentences summarizing Round 1 fixes applied so Round 2
    verifies convergence without ratcheting complexity or re-running open-ended Socratic ideation.
  - `"focus_files"` _(Round 2 optional)_: list of repo-relative file paths edited by Round 1 fixes
    (`workflow.py` automatically unions `focus_files` with Pass-2 snapshot delta files,
    `[[contracts]]` outputs, and 1-hop reverse-import dependents) so Round 2 re-runs only the
    universal lenses plus specialists impacted by Round 1's edits and slices `## Unified Diff`,
    `## Scoped Neighborhood Files`, and `Omitted Files` strictly to the expanded focus set.
  - `"prior_digest"` _(Round 2 optional)_: Pass 1's `"digest_snapshot"` object (`workflow.py` also
    recovers it automatically from `trajectory()` when omitted) so Stage 0 flags any newly
    introduced `pub`/`export` signature, suppression, or import.
  - `"model"` _(optional)_: `"inherit"` (default), `"flash_lite"`, `"flash"`, or `"pro"` for
    tactical lenses.
  - `"macro_model"` _(optional)_: `"inherit"` (default), `"flash_lite"`, `"flash"`, or `"pro"` for
    the Macro Critic and `"holistic"` Stage-2 Arbiter (`"step"` Stage-2 arbitration uses `"model"`).

### Triage & Handoff Rules

- **Core Engineering Axiom check:** Verify every `auto_fix` item's `reachability` trace (`file`,
  `line_start..line_end`, `symbol`, `reviewers`) before applying it—discard findings that guard
  unreachable states or duplicate upstream UI checks.
- **`S2 <-> S3` decision handoff (`.agents/skills/socratic-qa/SKILL.md`):** Apply valid independent
  `auto_fix` items first (reporting a concise `1`-sentence aggregate count/scope summary and calling
  out individual items only when they alter non-obvious runtime, CI, or contract behavior), then
  hand off surviving `needs_decision` items (`<= 3`) in causal `depends_on` order through
  `.agents/skills/socratic-qa/SKILL.md`—printing each dialog's focused briefing from `specimen`,
  `option_tradeoffs`, and `recommendation_sacrifice` directly above that dialog, decomposing any
  multi-axis `"open_frame"` item into sequential 1-axis steps, **auto-opening Decision 1's
  `ask_question` dialog immediately**, and pruning moot dependent children—appending settled answers
  monotonically to `approved_decisions` and noting any reusable `promote_to != "none"` or override
  invariant as a `1–2` line **Compounding Candidate** at the final local diff pause.
- **Trivial-fix Round 2 skip:** Skip Round 2 whenever Round 1 only touched tests, comments,
  `#[derive]` lists, visibility modifiers, docs, help text, or localized CSS tweaks.
- **Human `review_map` handoff briefing:** When stopping locally, use the final report's
  `"review_map"` (`reading_order`, `commit_seam_ledger`, `parity_and_governance`,
  `architectural_notes`) to present a concise architectural handoff summary in chat; write a
  standalone `pr_<slug>_diff_walkthrough.md` artifact only when explicitly requested by the user.

## Dynamic Review Cadence & Execution

### Single-Commit Branch (`1` Commit Total — Max 2 Rounds)

1. Implement the change and pass `just fix` and `just check`. If below the Review Trigger,
   `git commit` locally and stop.
2. Run **Round 1** (`base="HEAD"`). If `clean`, `git commit` locally, present the concise
   `review_map` summary, and stop.
3. Apply valid fixes / `ask_question` answers and pass `just fix` and `just check`. Run **Round 2**
   (`base="HEAD"`, `prior_fixes`, `focus_files`) only when Round 1 modified non-trivial logic,
   concurrency, wire contracts, CI, or module boundaries; re-run `just fix` and `just check`, then
   seal with `git commit` locally.

### Multi-Commit Plans & Commit Chains (`>= 2` Commits)

Default to **end-of-branch holistic convergence** (`base="origin/main..."`, max `2` rounds) without
an upfront cadence modal, using the alternate modes below when requested by the user or warranted by
risk:

1. **End-of-branch holistic (default, `base="origin/main..."`, max `2` rounds):** Seal each atomic
   commit locally under `just fix` and `just check`, run Holistic Round 1 (co-scheduling Tactical
   Lenses + Macro Critic + conditional Arbiter) across the full branch, fold any valid fixes into
   their owning commits per `.agents/skills/git-workflow/SKILL.md`, and run Round 2 (`prior_fixes`,
   `focus_files`) only on non-trivial fixes.
2. **Tiered step + holistic (`"flash"` per triggered step + `"inherit"` holistic at end):** Optional
   for high-risk concurrency, numerical/math, wire-protocol, or `unsafe` chains (`1` tactical round
   max per step with `"scope": "step"`, then holistic dual-mode convergence).
3. **Per-commit or skip (`just check` only):** Walk `<sha>~1..<sha>` when explicitly requested, or
   skip LLM review on pure docs, config, or formatter sweeps.

Always stop locally after sealing commit(s)—never run `git push` unless explicitly requested in the
current turn.

## Package Structure & Progressive References

- Implementation lives under `.agents/skills/review-loop/scripts/host_bridge.py` (`uv run --locked`
  Python `3.15+` subprocess bridge for `run_workflow`) and
  `.agents/skills/review-loop/scripts/review_loop/` (`decoders.py`, `schema.py`, `git_diff.py`,
  `static_checks.py`, `digest_scanners.py`, `digest.py`, `rubric.py`, `round2_focus.py`,
  `deduplicate.py`, `arbiter/{__init__,macro,arbitrate}.py`, `workflow.py`, importing the shared
  single-axis validator from `.agents/skills/socratic-qa/scripts/single_axis.py`) with co-located
  `pytest` `*_test.py` suites and `git_test_support.py` (`just check-tests-python`).
- Tactical prompts slice [checklist.md](./references/checklist.md) (and any optional declarative
  `[review].overlay_path` configured in `project.toml`) automatically—do **not** read `checklist.md`
  or the project review overlay into the main conversation unless editing the review rubric itself.
