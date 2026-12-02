---
name: review-loop
description: >-
  Runs dynamic path-routed parallel adversarial code review via run_workflow using 2 universal lenses plus up to 4 domain
  specialists (Systems/Math, UI/Layout/CSS, CI/Build/Tooling, Linters/Agentic Meta). Use for per-commit (1-round) and
  end-of-branch holistic (up to 2-round) reviews after make check on risky domains or >= 4 source-code files.
---

# Adversarial Review Loop

This skill runs isolated, read-only `research` reviewers in parallel via `run_workflow`. `rubric.py` dynamically selects **2
universal lenses** (`simplification-architecture` and `idioms-tests-docs`) plus **only the path-matched domain specialists**
(`systems-concurrency-math`, `ui-layout-css-a11y`, `ci-build-tooling`, `linters-agentic-meta`), scoping each reviewer's file
list to its relevant neighborhood and fusing cross-lens duplicates deterministically. Pair with
`.agents/skills/git-workflow/SKILL.md` for branching, commit seams, and fixup sealing.

## Review Trigger

- **Required** after `make fix` and `make check` on commits touching concurrency, numerical/math, wire-protocol, CI/tooling,
  custom-linter, or `>= 4` source-code files, and whenever the user explicitly asks for a code review.
- **Optional (skip per-step LLM review)** on localized `<= 3`-file edits and pure docs/config commits once `make fix` and
  `make check` pass cleanly (on multi-commit branches, the holistic review still audits the full branch).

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
    - `"<A>..<B>"` / `"<A>...<B>"`: explicit committed range when auditing historical commits.
  - `"user_goal"`: 1–2 sentences stating **strictly** the user's desired product/UX outcome (never list or defend your own
    chosen implementation mechanics, hooks, scripts, or abstractions—reviewers are explicitly empowered to challenge
    over-engineered mechanics as `needs_decision`).
  - `"prior_fixes"` _(Round 2 only)_: 1–3 sentences summarizing Round 1 fixes applied so Round 2 verifies convergence without
    ratcheting complexity.
  - `"focus_files"` _(Round 2 optional)_: list of repo-relative file paths edited by Round 1 fixes so Round 2 re-runs only the
    universal lenses plus specialists matching Round 1's edits rather than unrelated domains.
  - `"model"` _(optional)_: `"inherit"` (default), `"flash_lite"`, `"flash"`, or `"pro"`—override only when requested.

### Triage Rules

- **Core Engineering Axiom check:** Verify every `auto_fix` item's `reachability` trace (`file`, `line_start..line_end`,
  `symbol`, `reviewers`) before applying it—discard findings that guard unreachable states or duplicate upstream UI checks.
- **`needs_decision` handling:** Apply valid independent `auto_fix` items first, then ask genuine `needs_decision` trade-offs
  (including Law 2 over-engineering challenges) via `ask_question` with `(Recommended) <recommendation>` first followed by
  `alternatives`.
- **Trivial-fix Round 2 skip:** Skip Round 2 whenever Round 1 only touched tests, comments, `#[derive]` lists, visibility
  modifiers, docs, help text, or localized CSS tweaks.

## Single-Commit vs. Multi-Commit Execution

### Single-Commit Branch (`1` Commit Total — Max 2 Rounds)

1. Implement the change and pass `make fix` and `make check`. If below the Review Trigger, `git commit` and finish.
2. Run **Round 1** (`base="HEAD"`). If `clean`, `git commit` and finish (`1` round total—do **not** run a separate branch
   review).
3. Apply valid fixes / `ask_question` answers and pass `make fix` and `make check`. If edits were non-trivial production logic,
   control flow, concurrency, wire contracts, CI, or module boundaries, run **Round 2** (`base="HEAD"`, `prior_fixes`,
   `focus_files`), apply any final valid `auto_fix`, and re-run `make fix` and `make check`. Seal with `git commit`.

### Multi-Commit Branch (`>= 2` Commits — 1 Round/Step + Max 2 Rounds Holistic)

1. **Per-step gate (before each commit, strictly max `1` round):**
   - Implement the atomic step and pass `make fix` and `make check`.
   - If the step meets the Review Trigger, run **1 round** (`base="HEAD"`), apply valid fixes / `ask_question` answers, and
     re-run `make fix` and `make check` (never run Round 2 mid-chain). Seal the step with `git commit`.
2. **End-of-branch holistic convergence gate (`base="origin/main..."`, max `2` rounds):**
   - Once all planned commits are committed locally, run **Holistic Round 1** (`base="origin/main..."`).
   - If `clean`: **stop immediately**—the branch has converged (`0` amendments needed).
   - Otherwise, apply valid fixes in the working tree and pass `make fix` and `make check`. Run **Holistic Round 2**
     (`base="origin/main..."`, `prior_fixes`, `focus_files`) only if Round 1 modified non-trivial production/CI/tooling code
     (skip on test/comment/doc/help-only fixes). Fold fixes into their owning local commits per
     `.agents/skills/git-workflow/SKILL.md`.

Always stop locally after sealing commit(s)—never run `git push` unless explicitly requested in the current turn.

## Package Structure & Progressive References

- Implementation lives under `.agents/skills/review-loop/scripts/review_loop/` (`git_diff.py`, `static_checks.py`, `rubric.py`,
  `deduplicate.py`, `workflow.py`) with `unittest` suites under `scripts/tests/` (`make check-tests-python`).
- Reviewer prompts slice [checklist.md](./references/checklist.md) automatically—do **not** read `checklist.md` into the main
  conversation unless editing the review rubric itself.
