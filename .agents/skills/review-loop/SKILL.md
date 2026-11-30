---
name: review-loop
description: >-
  Runs a fresh-context parallel adversarial code review via run_workflow targeting concurrency/lifecycle races, Law 2
  simplifications, SLAP/granularity, layering, idioms, comment hygiene, and UX. Required after make check on concurrency,
  numerical/VM, wire-protocol, custom-linter, or >= 4-file changes, and whenever the user asks for a code review.
---

# Adversarial Review Loop

This skill runs three isolated, read-only `research` reviewers in parallel via `run_workflow` (each receiving only its own
assigned lens—plus any path-triggered domain `## Addendum`—from `checklist.md`) and fuses paraphrased cross-lens duplicates via
spatial/symbol overlap (`file`, `line_start..line_end`, `symbol`) + shared defect-token clustering.

## When to Run

- **Required** after `make check` on concurrency, numerical/perturbation/VM, wire-protocol, custom-linter, or `>= 4`-file
  changes, and whenever the user explicitly asks for a code review.
- **Optional** on localized `<= 3`-file UI, documentation, config, or mechanical cleanup edits once `make fix` and `make check`
  pass cleanly.

## Procedure (Max 2 Rounds)

1. **Pass static gates first:** Run `make fix` and `make check` before invoking the workflow so compiler, formatter, spelling,
   type, linter, unit-test, and `embed-assets` issues never waste reviewer attention.
2. **Launch Round 1:** Call `run_workflow` with:
   - `Script`:
     `"import sys; sys.path.insert(0, '.agents/skills/review-loop/scripts'); import review_loop; await review_loop.run_review(globals())"`
   - `Description`: `"Run fresh-context adversarial review"`
   - `Args`:
     - `"base"`: `"HEAD"` for uncommitted working-tree + untracked changes (default), or a commit range such as
       `"HEAD~1..HEAD"` when reviewing already-committed work without mixing dirty working-tree edits.
     - `"scope_note"`: 1–3 sentences stating **only** explicit user-approved product/UX choices and non-goals. Do **not**
       narrate your own implementation choices in `scope_note` (reviewers are instructed to challenge implementation
       mechanics).
     - `"model"` _(optional)_: `"inherit"` (default), `"flash_lite"`, `"flash"`, or `"pro"`—override only when explicitly
       requested by the user.
3. **Act on the returned JSON (`static_issues`, `auto_fix`, `needs_decision`):**
   - **`clean` (`0` issues across all lists):** Stop the loop and report completion (or pause for commit confirmation).
   - **Evaluate `reachability` against the Core Engineering Axiom:** Critically verify every `auto_fix` item's `reachability`
     trace (`file`, `line_start..line_end`, `symbol`, `reviewers`) before applying it—discard any finding that proposes
     guarding an unreachable state or duplicating upstream UI validation/deduplication.
   - **`needs_decision` is non-empty:** Apply valid independent `auto_fix` items first (holding any coupled to a pending
     question), then present genuine `needs_decision` items to the user via `ask_question` with
     `(Recommended) <recommendation>` first followed by `alternatives`. Apply the chosen answers and run `make fix` and
     `make check`.
   - **When to run Round 2 (hard cap of 2 rounds total):**
     - **Skip Round 2** if Round 1 only touched comments, `#[derive]` lists, `pub`/`private` visibility modifiers, or localized
       doc/CSS tweaks.
     - **Run Round 2** whenever Round 1 or post-`ask_question` edits modified non-trivial logic, control flow, concurrency,
       wire contracts, or module boundaries—passing `"prior_fixes"` in `Args` (1–3 sentences summarizing the Round 1 fixes
       applied) so Round 2 verifies minimal-ceremony convergence without ratcheting complexity. Apply any valid final
       `auto_fix` items, re-run `make fix` and `make check`, and finish.

## Package Structure & Progressive References

- Implementation lives under `.agents/skills/review-loop/scripts/review_loop/` (`git_diff.py`, `static_checks.py`, `rubric.py`,
  `deduplicate.py`, `workflow.py`) with standard-library `unittest` suites under `scripts/tests/` (`make check-tests-python`).
- Reviewer prompts automatically slice [checklist.md](./references/checklist.md) inside Python—do **not** read `checklist.md`
  into the main conversation unless editing the review rubric itself.
