---
name: review-loop
description: >-
  Runs dynamic path-routed parallel adversarial code review via run_workflow using 2 universal lenses plus up to 4 domain
  specialists (Systems/Math, UI/Layout/CSS, CI/Build/Tooling, Linters/Agentic Meta). Use after make check on risky
  single-commit changes, or with upfront user-selected cadence/model options across multi-commit plans and commit chains.
---

# Adversarial Review Loop

This skill runs isolated, read-only `research` reviewers in parallel via `run_workflow`. `rubric.py` dynamically selects **2
universal lenses** (`simplification-architecture` and `idioms-tests-docs`) plus **only the path-matched domain specialists**
(`systems-concurrency-math`, `ui-layout-css-a11y`, `ci-build-tooling`, `linters-agentic-meta`), scoping each reviewer's file
list to its relevant neighborhood and fusing cross-lens duplicates deterministically. Pair with
`.agents/skills/git-workflow/SKILL.md` for branching, commit seams, and fixup sealing.

## Review Trigger

- **Single-commit risky changes:** Run after `make fix` and `make check` on changes touching concurrency, numerical/math,
  wire-protocol, CI/tooling, custom-linter, or `>= 4` source-code files, and whenever the user explicitly asks for a review
  (ask via `ask_question` first when a multi-file change is purely mechanical and already proven by `make check`).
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
    - `"HEAD"` (default): diffs `HEAD` vs. live working tree + untracked files (used **before** `git commit` on step reviews).
    - `"origin/main..."`: diffs `merge-base(origin/main, HEAD)` vs. live working tree + untracked files and injects
      `## Branch Commit Chain` when `>= 2` commits exist (used for whole-branch holistic convergence reviews, isolating
      upstream `origin/main` commits while seeing uncommitted Holistic Round 1 fixes).
    - `"<A>..<B>"` / `"<A>...<B>"`: explicit committed range (e.g., `"<sha>~1..<sha>"` when reviewing individual commits).
  - `"user_goal"`: 1–2 sentences stating **strictly** the user's desired product/UX outcome (never list or defend your own
    chosen implementation mechanics, hooks, scripts, or abstractions—reviewers are explicitly empowered to challenge
    over-engineered mechanics as `needs_decision`).
  - `"approved_decisions"` _(optional)_: string or list of 1–3 concise bullets recording **only** architectural/scope choices
    the user explicitly selected via `ask_question` so reviewers treat them as settled without re-asking the user (never list
    unapproved agent choices here).
  - `"prior_fixes"` _(Round 2 only)_: 1–3 sentences summarizing Round 1 fixes applied so Round 2 verifies convergence without
    ratcheting complexity.
  - `"focus_files"` _(Round 2 optional)_: list of repo-relative file paths edited by Round 1 fixes so Round 2 re-runs only the
    universal lenses plus specialists matching Round 1's edits rather than unrelated domains.
  - `"model"` _(optional)_: `"inherit"` (default), `"flash_lite"`, `"flash"`, or `"pro"`.

### Triage Rules

- **Core Engineering Axiom check:** Verify every `auto_fix` item's `reachability` trace (`file`, `line_start..line_end`,
  `symbol`, `reviewers`) before applying it—discard findings that guard unreachable states or duplicate upstream UI checks.
- **`needs_decision` handling:** Apply valid independent `auto_fix` items first, then ask genuine `needs_decision` trade-offs
  (including Law 2 over-engineering challenges) via `ask_question` with `(Recommended) <recommendation>` first followed by
  `alternatives`.
- **Trivial-fix Round 2 skip:** Skip Round 2 whenever Round 1 only touched tests, comments, `#[derive]` lists, visibility
  modifiers, docs, help text, or localized CSS tweaks.

## Dynamic Review Cadence & Execution

### Single-Commit Branch (`1` Commit Total — Max 2 Rounds)

1. Implement the change and pass `make fix` and `make check`. If below the Review Trigger, `git commit` locally and stop.
2. Run **Round 1** (`base="HEAD"`). If `clean`, `git commit` locally and stop (`1` round total).
3. Apply valid fixes / `ask_question` answers and pass `make fix` and `make check`. Run **Round 2** (`base="HEAD"`,
   `prior_fixes`, `focus_files`) only when Round 1 modified non-trivial logic, concurrency, wire contracts, CI, or module
   boundaries; re-run `make fix` and `make check`, then seal with `git commit` locally.

### Multi-Commit Plans & Commit Chains (`>= 2` Commits — User-Controlled Cadence)

During upfront alignment on a multi-commit task (or before reviewing an existing commit chain), include **one** `ask_question`
with a risk-matched `(Recommended)` default so the user chooses between whole-run automation and per-commit control:

1. **End-of-branch holistic only (`base="origin/main..."`, max `2` rounds):** Fast set-and-forget default when `make check`
   guards intermediate commit seams; run Holistic Round 1 once all planned commits are committed locally, fold any valid fixes
   into owning commits per `.agents/skills/git-workflow/SKILL.md`, and run Round 2 only on non-trivial production/CI fixes.
2. **Tiered set-and-forget (`"flash"` per triggered step + `"inherit"` holistic at end, or `"inherit"` throughout):** Best for
   high-risk concurrency, numerical/math, wire-protocol, or `unsafe` chains where catching a Commit 1 flaw early avoids
   downstream rework (`1` round max per step, then holistic convergence).
3. **Decide per commit:** Pause after `make check` on each commit (or walk `<sha>~1..<sha>` across an existing chain) and ask
   whether to run deep (`"inherit"`/`"pro"`), fast (`"flash"`), or skip review for that individual commit.
4. **Skip LLM review (`make check` only):** For docs, config, or mechanical refactors.

Always stop locally after sealing commit(s)—never run `git push` unless explicitly requested in the current turn.

## Package Structure & Progressive References

- Implementation lives under `.agents/skills/review-loop/scripts/review_loop/` (`git_diff.py`, `static_checks.py`, `rubric.py`,
  `deduplicate.py`, `workflow.py`) with `unittest` suites under `scripts/tests/` (`make check-tests-python`).
- Reviewer prompts slice [checklist.md](./references/checklist.md) automatically—do **not** read `checklist.md` into the main
  conversation unless editing the review rubric itself.
