---
name: review-loop
description: >-
  Runs dynamic path-routed parallel adversarial code review via run_workflow using a Stage-0 zero-truncation structural digest,
  2 universal lenses + up to 4 domain specialists, an auto-triggered parallel Zero-Base Macro/Trajectory Critic, and a
  conditional Stage-2 Chief-Architect Arbiter. Use after make check on risky single-commit changes, or with upfront
  user-selected cadence/model options across multi-commit plans and commit chains.
---

# Adversarial Dual-Mode Review Loop

This skill runs isolated, read-only `research` reviewers in parallel via `run_workflow` inside a single three-stage pipeline:

1. **Stage 0 (`digest.py`):** Builds a 100%-coverage, non-truncated `Structural & Governance Digest` (prod/test/config LoC
   deltas, per-commit rename-vs-edit purity, `pub`/`export` signature deltas, `[prod]`/`[test]` import edges, peer boundary
   constants, aggregate `.github/workflows/*.yaml` triggers, active/next `ROADMAP.md` phases, non-blocking `governance_delta`,
   deterministic 4-part `review_map`, and a compact `digest_snapshot` for stateless Pass-2 delta checks).
2. **Stage 1 (`rubric.py` + `arbiter.py`):** Runs **2 universal tactical lenses** (`simplification-architecture` and
   `idioms-tests-docs`) plus **only the path-matched domain specialists** (`systems-concurrency-math`, `ui-layout-css-a11y`,
   `ci-build-tooling`, `linters-agentic-meta`) **in parallel** with an auto-triggered, checklist-free **`Macro Critic`**
   (`macro-architecture-trajectory`) on holistic and structural reviews (`~0 s` marginal macro wall-clock latency).
3. **Stage 2 (`arbiter.py`, `0 ms` bypass when Stage 1 has `0` findings):** Whenever `macro-architecture-trajectory` ran and
   Stage 1 emitted candidate findings, runs a single `Chief-Architect Arbiter` (`research`) enforcing `S3 Approved Decisions` >
   `S0` > `Hot-Path Sympathy` (`AGENTS.md` §1 & Law 2) > `Single-Authority Minimalism` (Law 3) & `Phase N+1 Trajectory` >
   `Local DRY/SLAP` to veto cross-tier regressions, cluster cross-file root causes, cap `needs_decision <= 3` under a 4-Gate
   Materiality Floor, and enrich `review_map`.

Pair with `.agents/skills/git-workflow/SKILL.md` for pre-code seam alignment, branching, fixup sealing, and local PR handoff.

## Review Trigger

- **Single-commit risky changes:** Run after `make fix` and `make check` on changes touching concurrency, numerical/math,
  wire-protocol, CI/tooling, custom-linter, public/exported contracts, or `>= 4` source-code files, and whenever the user
  explicitly asks for a review (ask via `ask_question` first when a multi-file change is purely mechanical and already proven
  by `make check`).
- **Localized / low-risk edits:** Skip LLM review on localized `<= 3`-file edits and pure docs/config commits once `make fix`
  and `make check` pass cleanly.
- **Multi-commit plans & commit chains (`>= 2` commits):** Align upfront with the user via `ask_question` (see **Dynamic Review
  Cadence** below) so they can either set-and-forget for the whole run or decide per commit.

## Workflow Invocation & Triage

Invoke `run_workflow` only after `make fix` and `make check` pass:

- `Script`:
  `"import sys; sys.path.insert(0, '.agents/skills/review-loop/scripts'); import review_loop; await review_loop.run_review(globals())"`
- `Description`: `"Run fresh-context adversarial review"`
- `Args`:
  - `"base"`:
    - `"HEAD"` (default): diffs `HEAD` vs. live working tree + untracked files (used **before** `git commit` on single-commit
      branches and intermediate step reviews).
    - `"origin/main..."` (or `"<upstream>..."`): diffs `merge-base(<upstream>, HEAD)` vs. live working tree + untracked files
      and injects `## Branch Commit Chain` when `>= 2` commits exist (used for whole-branch holistic convergence reviews).
    - `"<A>..<B>"` / `"<A>...<B>"`: explicit committed range (e.g., `"<sha>~1..<sha>"` when reviewing individual commits).
  - `"scope"` _(optional)_: `"holistic"` or `"step"`. Auto-defaults to `"step"` (suppressing the Macro Critic) when
    `prior_fixes` is empty and `base == "HEAD"` with `model in {"flash", "flash_lite"}` or `HEAD` already ahead of
    `origin/main`, and `"holistic"` otherwise. Pass `"scope": "step"` explicitly only when running an `"inherit"`/`"pro"` step
    check on uncommitted Commit 1 of a multi-commit plan.
  - `"user_goal"`: 1–2 sentences stating **strictly** the user's desired product/UX outcome (never list or defend your own
    chosen implementation mechanics, hooks, scripts, or abstractions—reviewers challenge over-engineering as `needs_decision`).
  - `"approved_decisions"` _(optional)_: string or list of concise bullets recording **only** architectural/scope choices the
    user explicitly selected via `ask_question`, recording both chosen and rejected options
    (`"Chosen: X (Rejected: Y — do not re-propose Y)"`) so reviewers never flip-flop across passes (never list unapproved agent
    choices here).
  - `"prior_fixes"` _(Round 2 only)_: 1–3 sentences summarizing Round 1 fixes applied so Round 2 verifies convergence without
    ratcheting complexity or re-running open-ended Socratic ideation.
  - `"focus_files"` _(Round 2 optional)_: list of repo-relative file paths edited by Round 1 fixes so Round 2 re-runs only the
    universal lenses plus specialists matching Round 1's edits.
  - `"prior_digest"` _(Round 2 optional)_: Pass 1's `"digest_snapshot"` object (`workflow.py` also recovers it automatically
    from `trajectory()` when omitted) so Stage 0 flags any newly introduced `pub`/`export` signature, suppression, or import.
  - `"model"` _(optional)_: `"inherit"` (default), `"flash_lite"`, `"flash"`, or `"pro"` for tactical lenses.
  - `"macro_model"` _(optional)_: `"inherit"` (default), `"flash_lite"`, `"flash"`, or `"pro"` for the Macro Critic and
    conditional Stage-2 Arbiter.

### Triage & Handoff Rules

- **Core Engineering Axiom check:** Verify every `auto_fix` item's `reachability` trace (`file`, `line_start..line_end`,
  `symbol`, `reviewers`) before applying it—discard findings that guard unreachable states or duplicate upstream UI checks.
- **Single consolidated `ask_question` batch:** Apply valid independent `auto_fix` items first, then ask genuine
  `needs_decision` trade-offs (`<= 3` when arbitrated) in **one** `ask_question` call with `(Recommended) ...` first followed
  by `alternatives`, appending answers monotonically to `approved_decisions`.
- **Trivial-fix Round 2 skip:** Skip Round 2 whenever Round 1 only touched tests, comments, `#[derive]` lists, visibility
  modifiers, docs, help text, or localized CSS tweaks.
- **Human `review_map` handoff briefing:** When stopping locally, use the final report's `"review_map"` (`reading_order`,
  `commit_seam_ledger`, `parity_and_governance`, `architectural_notes`) to present a concise architectural handoff summary—and
  on large branches (`>= 15` touched files or `>= 3` commits), write a standalone `pr_<slug>_diff_walkthrough.md` artifact in
  `<appDataDir>/brain/<conversation-id>/`.

## Dynamic Review Cadence & Execution

### Single-Commit Branch (`1` Commit Total — Max 2 Rounds)

1. Implement the change and pass `make fix` and `make check`. If below the Review Trigger, `git commit` locally and stop.
2. Run **Round 1** (`base="HEAD"`). If `clean`, `git commit` locally, present the concise `review_map` summary, and stop.
3. Apply valid fixes / `ask_question` answers and pass `make fix` and `make check`. Run **Round 2** (`base="HEAD"`,
   `prior_fixes`, `focus_files`) only when Round 1 modified non-trivial logic, concurrency, wire contracts, CI, or module
   boundaries; re-run `make fix` and `make check`, then seal with `git commit` locally.

### Multi-Commit Plans & Commit Chains (`>= 2` Commits — User-Controlled Cadence)

During upfront alignment on a multi-commit task (or before reviewing an existing commit chain), include **one** `ask_question`
with a risk-matched `(Recommended)` default so the user chooses between whole-run automation and per-commit control:

1. **End-of-branch holistic only (`base="origin/main..."`, max `2` rounds):** Fast set-and-forget default when `make check`
   guards intermediate commit seams; run Holistic Round 1 (co-scheduling Tactical Lenses + Macro Critic + conditional Arbiter)
   once all planned commits are committed locally, fold any valid fixes into owning commits per
   `.agents/skills/git-workflow/SKILL.md`, and run Round 2 (`prior_fixes`, `focus_files`) only on non-trivial fixes.
2. **Tiered set-and-forget (`"flash"` per triggered step + `"inherit"` holistic at end, or `"inherit"` throughout):** Best for
   high-risk concurrency, numerical/math, wire-protocol, or `unsafe` chains (`1` tactical round max per step with
   `"scope": "step"`, then holistic dual-mode convergence).
3. **Decide per commit:** Pause after `make check` on each commit (or walk `<sha>~1..<sha>` across an existing chain) and ask
   whether to run deep (`"inherit"`/`"pro"`), fast (`"flash"`), or skip review for that individual commit.
4. **Skip LLM review (`make check` only):** For docs, config, or mechanical refactors.

Always stop locally after sealing commit(s)—never run `git push` unless explicitly requested in the current turn.

## Package Structure & Progressive References

- Implementation lives under `.agents/skills/review-loop/scripts/review_loop/` (`git_diff.py`, `static_checks.py`,
  `digest_scanners.py`, `digest.py`, `rubric.py`, `deduplicate.py`, `arbiter.py`, `workflow.py`) with `unittest` suites under
  `scripts/tests/` (`make check-tests-python`).
- Tactical prompts slice [checklist.md](./references/checklist.md) automatically—do **not** read `checklist.md` into the main
  conversation unless editing the review rubric itself.
