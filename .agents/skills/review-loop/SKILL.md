---
name: review-loop
description: >-
  Runs dynamic path-routed parallel adversarial code review via run_workflow using a Stage-0
  zero-truncation structural digest with .cache/ Pass-1 tree-SHA handoff, 1 universal verification
  lens + 1 prod-only subtractive-simplification lens + up to 4 strictly disjoint domain specialists
  with smallest-first per-lens 65 KB diffs, an auto-triggered parallel Macro/Trajectory Critic, and
  a conditional Stage-2 Chief-Architect Arbiter. Use after just check on risky single-commit
  changes and end-of-branch holistic reviews across multi-commit branches.
---

# Adversarial Dual-Mode Review Loop

This skill runs isolated, read-only `research` reviewers in parallel via `run_workflow` across a
three-stage pipeline:

1. **Stage 0 (`digest.py`, `pass1_cache.py`, & `S0` `tools/tarski digest`):** Builds a
   zero-truncation `Structural & Governance Digest` via `S0` AST parsers (prod/test/config LoC
   deltas, per-commit rename-vs-edit purity, `pub`/`export` signature deltas, `[prod]`/`[test]`
   import edges, peer boundary constants, `.github/workflows/*.yaml` triggers, active/next roadmap
   milestones, `governance_delta`, 4-part `review_map`, and `digest_snapshot`). On Round 1 over a
   live worktree (`HEAD` or `<upstream>...`), `pass1_cache.py` snapshots `pass1_tree_sha` via a
   temporary `GIT_INDEX_FILE` (`0` `.git/index` edits) and persists up to `4` recent
   `{ branch, base_rev, pass1_tree_sha, digest_snapshot }` entries under
   `.cache/review_loop_pass1.json`. On Round 2, it diffs `pass1_tree_sha -> worktree` automatically
   (falling back to full-branch diff if missing or GC'd) and short-circuits at Stage 0
   (`skipped_reason="non_logic_pass2_delta"`, `0` LLM tokens) whenever Pass-2 edits touch only
   passive non-specialist-owned docs (`*.md`, `docs/**`) or `tools/dictionaries/**` (overridable via
   `force_round2: true`; `*_test.*`, `docs/proofs/**`, and `.agents/**` still run Round 2).
2. **Stage 1 (`rubric.py` + `arbiter/macro.py`):** Co-schedules strictly orthogonal tactical lenses
   in parallel with an auto-triggered, checklist-free **`Macro Critic`**
   (`macro-architecture-trajectory`, `<= 6` reads, live `pass2_macro_trigger` in Round 2):
   - **`core-correctness-and-verification`** (`1` universal verification lens;
     `read_file <= 20 + domain_omitted_files`): runtime/boundary safety, test oracles & `#[cfg]`
     parity, cross-OS process/file semantics, resource cleanup, and doc/contract accuracy.
   - **`subtractive-simplification`** (`1` prod/config-only subtractive design lens, automatically
     skipped on test-only and passive-doc diffs; `read_file <= 12 + prod_omitted_files` over a
     prod-filtered `65 KB` diff): redundant/derived state deletion (`Law 3`), cohesive signatures &
     `unsafe` minimization (`Law 2`), zero-prod-caller pruning, and Functional Core / deep-module
     cohesion (`Law 1`).
   - **Up to `4` strictly disjoint path-matched code-only domain specialists**
     (`systems-concurrency-math`, `ui-layout-css-a11y`, `ci-build-packaging`,
     `analyzers-and-agentic`; `read_file <= 20 + domain_omitted_files`). Each tactical lens receives
     a dedicated **`65 KB` domain-partitioned inline diff** packed smallest-first within
     `(prod, test, doc/config)` tiers so large files never starve sibling prod modules, batches
     independent `read_file` calls in parallel (reading full files when `--unified=3` hunks leave
     surrounding struct/caller context unclear), and caps `search_web <= 3`.
3. **Stage 2 (`arbiter/arbitrate.py`, `0 ms` bypass when Stage 1 has `0` findings):** Whenever
   `macro-architecture-trajectory` ran (with Stage-1 findings) or any lens emitted `needs_decision`,
   runs a single `Chief-Architect Arbiter` (`research`, `model` on `"step"` and `macro_model` on
   `"holistic"`) enforcing `S3 Approved Decisions` > `S0` > `Hot-Path Sympathy` (`AGENTS.md` §1 &
   Law 2) > `Single-Authority Minimalism` (Law 3) & `Phase N+1 Trajectory` > `Local DRY/SLAP`. It
   vetoes cross-tier regressions, reclassifies `S0..S2`-dominated `D*`/`M*` items into
   `promoted_auto_fixes` (fusing duplicates into surviving tactical `A*` items via
   `deduplicate.py`), orders `needs_decision <= 3` causally with schema-validated Decision Brief
   packets (`resolution_mode` `'open_frame' | 'single_axis_commit'`, `conviction`
   `'strong' | 'lean' | 'toss_up'`, `question`, optional `2–6` line `specimen` [`""` on
   commit-seam/whole-branch forks], unified `options` projecting `option_tradeoffs` with
   `mechanics`/`pros`/`cons`, `depends_on`, and `promote_to`), and enriches `review_map`.

Pair with `.agents/skills/git-workflow/SKILL.md` and `.agents/skills/socratic-qa/SKILL.md` for
pre-code seam alignment, `S2 <-> S3` decision resolution, fixup folding, and local PR handoff.

## Review Trigger & Pre-Review Gates

- **Mandatory Tier-3 mutation gate on Rust logic changes:** Whenever a branch modifies non-trivial
  numerical, concurrency, kernel, wire-validation, or verifier logic under `crates/` or
  `tools/tarski/crates/`, run local diff-scoped `just check-mutants` (or `just check-mutants-tarski`
  for `tools/tarski/`-only branches) **before** Round-1 `review-loop`.
- **Single-commit risky changes:** Run after `just fix` and `just check` (plus `just check-mutants`
  when triggered) on concurrency, numerical/math, wire-protocol, CI/tooling, custom-linter,
  public/exported contract, or `>= 4`-source-file edits, or whenever requested by the user.
- **Localized / low-risk edits:** Skip LLM review on localized `<= 3`-file edits and pure
  docs/config commits once `just fix` and `just check` pass.
- **Multi-commit branches (`>= 2` commits):** Default automatically to an **end-of-branch holistic
  review** (`base="origin/main..."`, max `2` rounds) once all planned commits pass `just check`.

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

- `Description`: `"Run fresh-context adversarial review"`

- `Args`:
  - `"base"`: `"HEAD"` (default uncommitted worktree diff before `git commit`), `"origin/main..."`
    (or `"<upstream>..."`, merge-base vs. live worktree + untracked files with
    `## Branch Commit Chain`), or `"<A>..<B>"` / `"<A>...<B>"` (committed range).
  - `"scope"` _(optional)_: `"holistic"` or `"step"`. Auto-defaults to `"step"` when `prior_fixes`
    is empty and `base == "HEAD"` with `model in {"flash", "flash_lite"}` or `HEAD` ahead of
    `origin/main`, and `"holistic"` otherwise.
  - `"user_goal"`: 1–2 sentences stating **strictly** the user's desired product/UX outcome (never
    list or defend chosen implementation mechanics, scripts, or abstractions).
  - `"approved_decisions"` _(optional)_: string or list recording explicit non-modal Phase-1 user
    choices or locked spec decisions (`"Chosen: X (Rejected: Y — do not re-propose Y)"`);
    `host_bridge.py` automatically captures the last `30` `ask_question` answers via `trajectory` in
    compact 1-line `- Q: ... -> A: ...` format.
  - `"prior_fixes"` _(Round 2 only)_: 1–3 sentences summarizing Round-1 fixes for Pass-1 -> Pass-2
    convergence verification.
  - `"force_round2"` _(Round 2 optional bool, default `false`)_: bypasses the Stage-0 passive-doc
    short-circuit.
  - `"prior_digest"` _(Round 2 optional)_: explicit `"digest_snapshot"` override when `.cache/` is
    unavailable.
  - `"model"` / `"macro_model"` _(optional)_: `"inherit"` (default), `"flash_lite"`, `"flash"`, or
    `"pro"`.

### Triage & Handoff Rules

- **Reachability & Anti-Cosmetic-Nitpick Check:** Verify every `auto_fix` item's `reachability`
  trace (`file`, `line_start..line_end`, `symbol`, `reviewers`) before editing, discarding findings
  that guard unreachable states, duplicate upstream checks, or raise pure wording/style nitpicks.
- **`S2 <-> S3` decision handoff (`.agents/skills/socratic-qa/SKILL.md`):** Apply valid independent
  `auto_fix` items first (reporting one concise aggregate count/scope sentence and calling out only
  non-obvious runtime, CI, or contract changes), then step through surviving `needs_decision` items
  (`<= 3`) in causal `depends_on` order via `.agents/skills/socratic-qa/SKILL.md`—rendering each
  Problem-First briefing from `specimen` (when non-empty) and `option_tradeoffs` (with Option 1's
  trade-off in `Downsides`), decomposing `"open_frame"` items into sequential 1-axis steps,
  auto-opening Decision 1's `ask_question` dialog, pruning moot children, appending settled choices
  to `approved_decisions`, and routing any reusable `promote_to != "none"` invariant via the
  deterministic 3-bucket Compounding Candidate rule in `.agents/skills/socratic-qa/SKILL.md` before
  stopping locally (Bucket 1: drop if already test/`S0`-enforced; Bucket 2: inline `S1` invariants
  and `S1`-coupled domain skills / `.agents/review_overlay.md` into the active PR; Bucket 3:
  auto-queue `S0` and portable `S2` work into `## Next S0 / S2 Maintenance PR` in
  `docs/plans/roadmap.md`, strictly omitted when empty).
- **Round-2 convergence & `review_map` handoff:** Run Round 2 (`prior_fixes`) when Round-1 fixes
  modify tests, proofs, `.agents/**`, or non-trivial code/CI/contracts (passive doc/dictionary
  deltas short-circuit at Stage 0). At the local stop, present a concise architectural handoff
  summary from `"review_map"` (`reading_order`, `commit_seam_ledger`, `parity_and_governance`,
  `architectural_notes`) without auto-pushing or writing standalone walkthrough artifacts unless
  explicitly requested.

## Dynamic Review Cadence

- **Single-commit branch (max `2` rounds):** Pass `just fix` + `just check` (+ `just check-mutants`
  when triggered) -> Round 1 (`base="HEAD"`) -> apply fixes & Round 2 (`prior_fixes`) if logic/tests
  changed -> `just fix` + `just check` -> local `git commit`.
- **Multi-commit branch (`>= 2` commits, max `2` holistic rounds):** Seal each atomic commit under
  `just fix` + `just check`, run `just check-mutants` when triggered, run Holistic Round 1
  (`base="origin/main..."`), fold fixes into owning commits per
  `.agents/skills/git-workflow/SKILL.md` (optionally using `"flash"` `"scope": "step"` checks during
  high-risk `unsafe`/SIMD/wire chains), and run Round 2 (`prior_fixes`) when code, tests, proofs, or
  contracts changed.

## Package Structure & References

- Code lives in `.agents/skills/review-loop/scripts/host_bridge.py` and
  `.agents/skills/review-loop/scripts/review_loop/` (`decoders.py`, `schema.py`, `git_diff.py`,
  `pass1_cache.py`, `digest_scanners.py`, `digest.py`, `rubric.py`, `deduplicate.py`,
  `arbiter/{__init__,macro,arbitrate}.py`, `workflow.py`, sharing `single_axis.py` from
  `socratic-qa`) with co-located `*_test.py` suites (`just check-tests-python`).
- Prompts slice [checklist.md](./references/checklist.md) and optional `[review].overlay_path`
  automatically—do **not** read them into the main conversation unless editing the rubric itself.
