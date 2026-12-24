---
name: socratic-qa
description: >-
  S2 <-> S3 architectural alignment and single-axis decision protocol: < 5s live S0 empirical
  ground-truth pre-flight, gated batched Blind Challenger with Downside-Elimination Synthesis,
  concise 1-sentence aggregate summary for auto-applied mechanical work, deterministic 3-bucket
  Compounding Candidate routing, modal-free pauses for SPEC_CONFLICT blocks or open questions,
  default auto-opened 1-axis ask_question dialogs below problem-first briefings with honest Pareto
  trade-off tables, 1-line Conviction + Flip Condition ((Toss-Up — Default) for 50/50 ties), and an
  isolated Antigravity Host Adapter (single_axis.py + ask_guard.py + 3s schedule wakeup bridge).
  Use whenever framing or resolving architectural, UX, scope, review-loop needs_decision, or
  spec-conflict choices.
---

# `S2 <-> S3` Architectural Alignment & Single-Axis Decision Protocol

This skill defines the modular `S2 <-> S3` alignment boundary across upfront planning,
mid-implementation `SPEC_CONFLICT` escalation, and post-review triage so `S0`, `S1`, and `S2`
converge on `S3` architectural intent without opaque confirmation menus, mechanical line-item dumps,
or bundled multi-axis dialogs.

## 1. Narrow-Waist `S2 <-> S3` Interface Contract

Callers (`AGENTS.md`, `.agents/skills/git-workflow/SKILL.md`, and
`.agents/skills/review-loop/SKILL.md`) couple strictly to this three-point boundary while phase
routing, single-axis validation (`scripts/single_axis.py`), and host UI mechanics stay encapsulated
inside `.agents/skills/socratic-qa/`:

1. **Inputs:** Disk-verified `S0` empirical ground truth + summary of auto-applied mechanical work +
   non-dominated design tension or `SPEC_CONFLICT` (from upfront planning, mid-implementation
   checks, or `review-loop` `needs_decision` packets).
2. **Phase Routing (§3):**
   - **`Phase 0` (`0` modals):** Transparent auto-execution of dominated mechanical work and
     single-defensible choices, reported as one concise aggregate sentence.
   - **`Phase 1` (`0` modals):** Plain-text halt strictly for unresolvable `SPEC_CONFLICT` blocks,
     open exploratory `S3` questions, or ambiguous optimization objectives.
   - **`Phase 2` (default):** Problem-first Markdown briefing with honest Pareto trade-off tables
     directly above **each** auto-opened `1`-axis `ask_question` dialog in root-first causal order.
3. **Outputs:**
   - Monotonic `approved_decisions` ledger entries
     (`"Chosen: X (Rejected: Y — do not re-propose Y)"`), capturing explicit `S3` choices from
     `ask_question` selections and plain-text alignment.
   - Override- or review-driven **Compounding Candidates**, routed deterministically via the
     **3-bucket routing rule (§3)** before stopping locally (ranked strictly downward: `S0` static
     check/test > `S1` invariant type/`assert!` > `S2` skill/rubric > `AGENTS.md`).

## 2. `S0` Empirical Pre-Flight, Gated Blind Challenger, & Falsification

Run these checks before recommending a design or framing a question (never print performative
persona headings, rhetorical self-Q&A scripts, or canned rubric labels in chat):

- **Measure `S0` ground truth first (`< 5s` live empirical probe rule):** Verify exact
  dependency/file counts, AST/build graph edges, runtime/CI constraints, and live tool behavior on
  disk before speaking to `S3`—never ask `S3` to adjudicate checkable empirical facts. Before citing
  any tool, CLI flag, CI action, or performance default in a plan or briefing, run a `< 5s` live
  `S0` probe on disk/CLI (or explicitly tag the statement `Unverified assumption`). When multi-file
  exploration outside `review-loop` spans `>= 4` untouched files, delegate to **one** read-only
  `research` subagent returning compact notes.

- **Gated Batched Blind Challenger (`<= 1` `research` subagent per planning batch or mid-PR
  structural pivot, `<= 6` `read_file` calls, `<= 3` concise challenges, zero unprompted feature
  additions; `0` subagents on localized bugfixes or `1–2`-commit edits):** Trigger strictly on
  objective structural boundaries—`>= 3`-commit plans, new `S0`/`S1`/`S2` subsystems, or forks
  touching wire/binary/schema/persistence formats, public API contracts, CI/release pipelines, `S0`
  verifier rules, or core UX/gesture paradigms (never on self-graded reversibility scores, and never
  spawning a 2nd Red-Team subagent or parallel per-fork challengers). Feed the subagent **blind**:
  provide only the problem statement, disk-verified `S0` facts, and standing architectural
  priors—**never** the main agent's tentative favorite—and challenge across four axes:
  1. **Concept deletion & single authority:** _Can an entire state table, config surface, or
     cross-layer sync point be deleted or derived from an existing owner instead of added?_
  2. **Stratum & portability boundaries (`S0` vs. `S1` vs. `S2`):** _Does `S1` stay zero-bloat and
     free of `S0`/`S2` policy while `S0`/`S2` tooling stays declarative and repo-agnostic?_
  3. **Deep-module & `<= 800`-LoC trajectory:** _Will the plan push any touched module toward a
     multi-concern monolith or strand shared logic needed by `Phase N+1`?_
  4. **Downside-Elimination Synthesis:** _Can a hybrid or reframed design eliminate the primary
     downside of the leading options without importing their complexity or extra state?_

  Quietly fold strictly dominated plan simplifications straight into the plan, and surface any
  genuine non-dominated root fork as Decision 1 in Phase 2.

- **Falsify tentative recommendations across six internal lenses (flip `(Recommended)` whenever an
  alternative wins, or mark `Toss-Up` on a genuine 50/50 tie):**
  1. **Root-Assumption & Subtractive-First Policy:** _Can we delete the concept or eliminate the
     failure mode by construction?_ When a prompt clause, heuristic, or rule misfires, **delete or
     relax the rigid clause causing the misfire** rather than stacking compensating `"never..."`
     anti-instructions.
  2. **Downside-Elimination Synthesis:** _Before locking a binary trade-off, can a clean synthesis
     eliminate the main downside of each candidate without adding ceremony or duplicate owners?_
  3. **Stratified Generality & Steady-State Simplicity (`S1` vs. `S0`/`S2`):** Keep `S1` shipping
     runtime minimal with flat data/loops over speculative abstractions; in `S0`/`S2` verifiers, CI
     compilers, and agentic workflows, favor clean zero-dependency declarative subsystems over
     brittle globs, wrappers, or cross-file sync points. Evaluate **steady-state complexity**, never
     one-time edit size.
  4. **Adversarial Boundary Red-Team:** _How does each candidate behave under concurrency,
     numerical/resource limits, cross-OS/shell/encoding edges, and `Local CLI == CI == IDE` parity?_
  5. **Trajectory, Portability, & Horizon Split:** _Can a false binary ("bloat the current milestone
     vs. lose generality") split cleanly into a right-sized seam now plus a tracked backlog item?_
  6. **Clarity & Anti-Ceremony:** _Which design leaves code, configs, and playbooks easiest to read
     without metric gaming or Rube-Goldberg paperwork?_

## 3. Execution Phases (`Phase 0` -> `Phase 1` / `Phase 2`)

### Phase 0 — Transparent Auto-Execution (`0` Modals, Concise Aggregate Summary)

- **Dominated mechanical work & single-defensible choices (`0` modals):** Auto-execute without a
  modal whenever one choice strictly dominates under `S3 Approved Decisions` > `S0 Verifiers/Tests`
  > `AGENTS.md` laws > `Local DRY`, or when **only `1` option is genuinely defensible** and the
  > alternatives are weak or broken ideas. Never classify config/version carve-outs, threshold
  > relaxations, dependency additions, or behavioral workarounds as `"dominated"`.
- **Discussion boundary (no premature policy/contract mutation):** Never auto-apply policy, prompt,
  or contract edits in Phase 0 when `S3` asked an open diagnostic, critique, or design question
  about them—answer in Phase 1 first so `S3` can steer objectives before files change.
- **Clean local stop & `1`-sentence aggregate summary:** Pause locally after `just check` with zero
  `"Ready to commit / proceed?"` or `"What would you like to do next?"` modals. Summarize
  auto-applied mechanical edits or `review-loop` `auto_fix` batches in **one concise aggregate
  count/scope sentence**, calling out an individual item only when it alters non-obvious runtime,
  CI, or contract behavior.
- **Deterministic 3-bucket Compounding Candidate routing (before local stop, zero new plan docs):**
  Whenever an override, bug, or `review-loop` `promote_to != "none"` finding surfaces a reusable
  lesson, route it deterministically instead of leaving passive chat notes:
  1. **Bucket 1 — Drop (already enforced):** Omit when a unit/property test or existing `S0`
     verifier already mechanically prevents recurrence.
  2. **Bucket 2 — Inline in the active PR:** Inline strictly `S1` invariants (types, `assert!`,
     tests) and `S1`-coupled domain skills or `.agents/review_overlay.md` directly into the active
     `S1` PR before stopping locally.
  3. **Bucket 3 — Auto-queue in `docs/plans/roadmap.md`:** Auto-queue `S0` verifier/CI upgrades and
     portable `S2` skill/playbook/guardrail work into `## Next S0 / S2 Maintenance PR` above active
     `## Phase N` in `docs/plans/roadmap.md` before stopping locally (never inline portable `S2`
     workflow skills into `S1` feature PRs, never add a 3rd plan doc, and omit the H2 when empty).

### Phase 1 — Modal-Free Halt (`SPEC_CONFLICT`, Open Questions, & Objective Framing, `0` Modals)

Pause in plain text without calling `ask_question` **only** when one of these holds:

1. **Unresolvable `SPEC_CONFLICT`:** Disk-verified `S0` facts, compiler rules, or runtime behavior
   contradict a mandatory requirement such that valid concrete options cannot yet be framed.
2. **Open Exploratory User Questions:** `S3` asks open architectural or diagnostic questions without
   requesting immediate execution; answer grounded in `S0` facts with honest trade-offs (proceeding
   straight into Phase 2's first `ask_question` dialog when actionable forks follow directly from
   `S3`'s direction).
3. **Ambiguous Optimization Objective / Chat Discussion:** The underlying value function or
   evaluation criteria are ambiguous, or `S3` asks to discuss in chat. Keep framing brief and
   concrete, then transition into Phase 2 once criteria crystallize.

### Phase 2 — Problem-First Briefing, Pareto Honesty, & Auto-Opened Single-Axis Commitment

Enter Phase 2 **automatically** on all upfront architectural/UX/scope forks and all surviving
`review-loop` `needs_decision` items (decomposing any multi-axis `"open_frame"` item into sequential
`1`-axis steps):

1. **Per-Dialog Problem-First Exposition:** Print clear top-level Markdown immediately above
   **each** individual `ask_question` dialog (never batch-printing `2..N` briefings turns earlier
   and firing bare zero-prose follow-up modals):
   - **Design Forks (competing designs across files or mechanisms):** Lead with **The Issue** (`1–3`
     plain-English sentences explaining what clashes and why it is a real fork), include a `2–6`
     line verbatim code/config snippet only when exact syntax clarifies the fork, add a concise
     **"In Practice"** trace (`1–3` concrete inputs/commands/outputs) whenever the fork is abstract,
     and render `| Option | What Changes | Upsides | Downsides |` with each option's concrete disk
     impact in its own row.
   - **Disposition Triage (do now vs. defer vs. skip on one patch):** Lead with **The Issue** plus a
     `1`-line **"What changes on disk (if done now)"**, an optional short snippet when syntax
     matters, and a compact trade-off table or bullets.
   - **Genuine Pareto Honesty & Auditable Numbers:** Present **`2–3` genuinely viable options only**
     (no straw-man filler), distinguish `S0` empirical facts from `S3` preference, **ban
     LLM-invented numeric scores** (cite only auditable `S0`-measured numbers inline, tagged as
     measured vs. estimate), and state material downsides with concrete numbers or failure modes in
     `Downsides` (writing _"no material downside"_ when none exists, without separate sacrifice
     prose).
   - **1-Line `Conviction` + `Flip Condition`:** End each briefing with one concise prose line
     (`**Conviction:** Strong | Lean | Toss-Up — **Flip condition:** <what flips the default>`)
     without multi-line rubric banners. Lead `options[0]` with `(Recommended)` on `Strong`/`Lean`
     calls and `(Toss-Up — Default)` on true 50/50 `Toss-Up` ties.
2. **Runway Disclosure & Single-Axis Causal Stepping:**
   - When `> 5` genuine forks exist up front, disclose the total count and root-to-leaf scope list
     before Decision 1.
   - Open Decision 1's `ask_question` dialog **automatically** right below its briefing via §4,
     deciding strictly `1` unbundled axis per call in root-first causal order, silently pruning
     downstream children rendered moot by an upstream answer, and locking unambiguous prose answers
     straight into `approved_decisions` (`0` confirmation modals).
   - **Two-Track `"Accept + Side-Question"` advance:** When `Other` pairs explicit assent with a
     follow-up question (`"1 sounds good—how does this interact with X?"`), lock the choice into
     `approved_decisions`, answer thoroughly, and print the next item's briefing right above the
     next dialog.

## 4. Antigravity Host UI & Hook Adapter (`single_axis.py`, `ask_guard.py`, & Wakeup Bridge)

`scripts/single_axis.py` provides the single shared structural validator imported by both
`.agents/hooks.json` -> `scripts/ask_guard.py` (under `python -S`) and `review-loop`
(`arbiter/arbitrate.py`):

- **Deterministic `PreToolUse` Bounds:**
  - Exactly `1` question (`len(questions) == 1`) with `is_multi_select: false`.
  - Single-line `question` (`12..260` chars) with at most `1` `?` outside backticks and no leading
    meta/proceed/confirm phrases (`"What would you like to do next..."`,
    `"How should/would we/you like to proceed..."`, `"Ready to commit/proceed/push..."`,
    `"Confirm that/the ..."`).
  - `2..4` distinct single-line `options` (`3..240` chars, `0` `?` outside backticks, no manual
    `"Other"`, no bare `Yes`/`No` pairs), with `(Recommended)` / `(Recommended ...)` or
    `(Toss-Up — Default)` leading `options[0]` only (forbidding both prefixes on `options[1:]`).
  - Zero multi-axis bundling across `question` and `options`: no paired markers (`part 1`/`part 2`,
    `(1)`/`(2)`, `(a)`/`(b)`, `[1]`/`[2]`), no top-level `;` clause chains outside backticks and
    parenthetical/bracketed qualifiers, and no `2x2` Cartesian option matrices.
- **Top-Level Briefing Visibility & Default `3s` Wakeup Bridge:**
  - Keep pre-dialog briefings in top-level chat Markdown (never buried inside artifacts or
    duplicated as a `- **Option A (Recommended):**` Markdown radio list).
  - **Before every substantive Phase-2 Markdown briefing (all models):** Long structured Markdown
    briefings can hit `<end_of_turn>` before emitting a trailing `ask_question` call. Execute three
    micro-steps per substantive briefing:
    1. Call
       `schedule(DurationSeconds=3, Prompt="Invoke ask_question now without extra wakeup text.")`
       with zero prose.
    2. Print that decision's Problem-First Markdown briefing ending with
       `"Opening the decision dialog now..."` and end the turn.
    3. On wakeup, call `ask_question` immediately with **zero extra chat text**.
  - **Zero-prose follow-ups:** When the briefing is already visible immediately above in chat, call
    `ask_question` directly with zero prose and no timer.
