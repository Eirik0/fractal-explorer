---
name: review-loop
description: >-
  Runs a fresh-context parallel adversarial code review via run_workflow targeting concurrency/lifecycle races, Law 2
  simplifications, layering, idioms, comment hygiene, and UX. Mandatory after make check on any multi-file or non-trivial code
  change, and whenever the user asks for a code review.
---

# Adversarial Review Loop

This skill runs three isolated, read-only `research` reviewers in parallel via `run_workflow` so author bias is broken and
multi-file review reads never bloat the main conversation context.

## Procedure (Max 2 Rounds)

1. **Pass static gates first:** Run `make fix` and `make check` before invoking the workflow so compiler, formatter, spelling,
   and linter issues never waste reviewer attention.
2. **Launch the review workflow:** Call `run_workflow` with:
   - `Script`:
     `"import sys; sys.path.insert(0, '.agents/skills/review-loop/scripts'); import review_loop; await review_loop.run_review(globals())"`
   - `Description`: `"Run fresh-context adversarial review"`
   - `Args`:
     - `"base"`: `"HEAD"` for uncommitted working-tree changes (default), or a git revision such as `"HEAD~1"` when reviewing
       committed work.
     - `"scope_note"`: 1–3 sentences stating agreed user decisions and explicit non-goals so fresh reviewers do not re-litigate
       settled choices.
3. **Act on the returned JSON (`static_issues`, `auto_fix`, `needs_decision`):**
   - **`clean` (`0` issues across all lists):** Stop the loop and report completion (or pause for commit inspection).
   - **`auto_fix` / `static_issues` only (`needs_decision` is empty):** Apply every unambiguous fix in one batched turn, run
     `make fix` and `make check`, and run **one** verification pass (Round 2) to confirm convergence.
   - **`needs_decision` is non-empty:** Apply any independent `auto_fix` items (or hold ones coupled to a decision), then ask
     the user every `needs_decision` item via `ask_question` with `(Recommended) <recommendation>` first followed by
     `alternatives`. Apply the chosen answers, run `make fix` and `make check`, and finish.

## Progressive References

- Reviewer prompts automatically load [checklist.md](./references/checklist.md) inside Python—do **not** read `checklist.md`
  into the main conversation unless editing the review rubric itself.
