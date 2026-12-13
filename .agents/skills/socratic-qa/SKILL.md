---
name: socratic-qa
description: >-
  Two-phase S2 <-> S3 architectural alignment protocol: S0 empirical ground-truth pre-flight,
  complete 1-line-per-item Phase 0 ledger for auto-applied work, Phase 1 open plain-text framing
  and assumption audit (with an S0 grounding/stopping rule and SPEC_CONFLICT routing), Phase 2
  per-dialog mechanics + symmetric trade-off briefing before 1-axis ask_question commitment, and
  an isolated Antigravity Host Adapter (ask_guard.py + schedule wakeup bridge). Use whenever
  framing or resolving architectural, UX, scope, review-loop needs_decision, or spec-conflict
  choices.
---

# Two-Phase `S2 <-> S3` Architectural Alignment & Single-Axis Decision Protocol

This skill defines the modular `S2 <-> S3` alignment boundary across upfront design,
mid-implementation `SPEC_CONFLICT` escalation, and post-review triage so `S0`, `S1`, and `S2`
converge on `S3` architectural understanding—never pressuring `S3` into narrow tactical frames or
optimizing for Goodhart brevity proxies—while keeping the alignment module portable across
repositories and agent hosts.

## 1. Narrow-Waist `S2 <-> S3` Interface Contract (Modularity & Protocol Isolation)

Callers (`AGENTS.md`, `.agents/skills/git-workflow/SKILL.md`, and
`.agents/skills/review-loop/SKILL.md`) couple strictly to this three-point boundary while all
internal phase routing and host UI mechanics stay encapsulated inside `.agents/skills/socratic-qa/`:

1. **Inputs:** Disk-verified `S0` empirical ground truth + complete inventory of auto-applied
   changes + non-dominated design tension or `SPEC_CONFLICT` (from upfront task analysis,
   mid-implementation verification, or `review-loop` `needs_decision` packets).
2. **Phase Routing (`Phase 0` / `Phase 1` / `Phase 2`):**
   - **Phase 0 (Transparent Auto-Execution, `0` modals):** Auto-apply strictly `S0..S2`-dominated
     mechanical work while listing `100%` of auto-applied changes in a `1`-line-per-item chat ledger
     before opening any decision dialog.
   - **Phase 1 (Open Framing & Assumption Audit, plain text, `0` modals):** Challenge underlying
     assumptions and explore the design space in plain text whenever the problem frame, abstraction
     layer, spec invariant, or multi-axis ontology is open.
   - **Phase 2 (Decision Briefing & Single-Axis Commitment):** Print a focused, plain-English
     briefing with symmetric pros/cons directly above each `ask_question` dialog, deciding `1`
     unbundled axis at a time.
3. **Outputs:**
   - Monotonic `approved_decisions` ledger entries
     (`"Chosen: X (Rejected: Y — do not re-propose Y)"`), capturing explicit `S3` choices from both
     Phase 1 plain-text alignment and Phase 2 `ask_question` selections.
   - Override- or review-driven **Compounding Candidates** (`1–2` lines at the final local diff
     pause, ranked strictly downward: `S0` static check/test > `S1` invariant type/`assert!` > `S2`
     skill/rubric > `AGENTS.md`).

## 2. `S0` Empirical Pre-Flight & Critical Falsification (Internal Method)

Before recommending any design or framing any question, run these checks internally (never print
performative persona headings, rhetorical self-Q&A scripts, or canned rubric labels in chat):

- **Measure `S0` empirical ground truth first:** Verify exact dependency/file counts, AST/build
  graph edges, runtime/CI constraints, and live tool behavior on disk before speaking to `S3`—never
  ask `S3` to adjudicate checkable empirical facts. When multi-file exploration outside
  `review-loop` spans `>= 4` files, delegate to **one** read-only `research` subagent returning
  compact notes so raw file reads do not bloat the main context.
- **Falsify tentative recommendations across five lenses (flip `(Recommended)` whenever an
  alternative wins):**
  1. **Root-Assumption & Zero-Base Deletion:** _Is the premise causing friction flawed? Can we
     delete the concept or eliminate the failure mode by construction instead of adding flags or
     patchwork?_
  2. **Stratified Generality & Steady-State Simplicity (`S1` vs. `S0`/`S2`):**
     - In **Stratum `S1` (shipping runtime)**, enforce strict zero-bloat minimalism and flat
       data/loops over speculative abstractions.
     - In **Strata `S0` and `S2` (static verifiers, CI/target graph, linters, agentic kernel)**,
       favor clean, zero-dependency, repo-agnostic in-house subsystems whenever tactical globs,
       wrappers, or waivers accumulate repeated special cases or cross-file sync points.
     - **Evaluate steady-state complexity, never one-time edit size:** Never treat a small, clean
       difference in code or config lines as a downside against a structurally cleaner design.
  3. **Adversarial Boundary Red-Team:** _How does each candidate fail under real concurrency,
     numerical/resource limits, cross-OS/shell/encoding boundaries, or `Local CLI == CI == IDE`
     parity edge cases governed by `AGENTS.md` and `docs/style/`?_
  4. **Trajectory, Portability, & Horizon Split:** _Does any option hinder upcoming roadmap phases
     or drop-in reuse across sibling repositories? Can a false binary ("bloat the current milestone
     vs. lose generality") split cleanly into a right-sized seam now plus a tracked backlog item?_
  5. **Clarity & Anti-Ceremony:** _Which design leaves code, configs, and workflows easiest to read
     and maintain without Goodhart metric gaming or Rube-Goldberg paperwork?_

## 3. Execution Phases (`Phase 0` -> `Phase 1` -> `Phase 2`)

### Phase 0 — Transparent Auto-Execution (`0` Modals, `100%` Change Ledger)

- **Dominated mechanical work (`0` modals):** Do not open dialogs when one choice strictly dominates
  under `S3 Approved Decisions` > `S0 Static Verifiers/Tests` > `AGENTS.md` architecture and
  performance laws > `Local DRY`, with zero UX, scope, public/wire contract, or subsystem trade-off.
  Never classify config/version carve-outs, threshold relaxations, dependency additions, or
  behavioral workarounds as `"dominated"`. Always pause locally after `just check` without
  `"Ready to commit / proceed?"` confirmation dialogs.
- **Complete Auto-Applied Change Ledger:** Zero modals must never mean hidden edits. Whenever
  presenting an upfront plan or post-`review-loop` decision handoff alongside contested choices,
  list **`100%` of auto-applied changes** (including routine mechanical `review-loop` `auto_fix`
  items) in a `1`-line-per-item chat ledger (_what changes on disk_ + _why `S0..S2` dominates_)
  before opening any decision dialog.

### Phase 1 — Open Framing & Assumption Audit (Plain-Text Dialogue, `0` Modals)

Enter Phase 1 plain-text dialogue (**never** calling `ask_question` or arming modal wakeup timers)
whenever **any** of these triggers holds across upfront planning, mid-implementation verification,
or post-review triage:

1. The abstraction layer, subsystem ontology, or tactical-patch vs. general in-house engine boundary
   is open.
2. `>= 2` coupled design axes interact such that discrete options cannot be framed honestly until
   the overarching architecture is agreed.
3. **Mid-implementation `SPEC_CONFLICT` or assumption collision:** Disk-verified `S0` facts,
   compiler rules, or runtime behavior contradict an assumed premise in a prompt, roadmap, or review
   finding (halt and surface the conflict openly rather than smuggling a local workaround).
4. `review-loop` emits a `needs_decision` item with `resolution_mode == "open_frame"`.
5. `S3` asks open architectural or exploratory questions.

In Phase 1:

- Separate verified `S0` empirical ground truth from `S3` architectural value judgments, challenge
  the root assumption causing friction, and present genuinely distinct candidates (including clean
  in-house subsystems and outside-the-box designs) with **symmetric upsides and downsides** for
  every candidate.
- **Epistemic `S0` Grounding & Stopping Rule:** Anchor questioning strictly in measurable `S0` facts
  and settled `S3` `approved_decisions` (never re-opening settled choices unless new `S0` empirical
  evidence contradicts an assumed premise, and never spiraling into ungrounded meta-debate over
  checkable facts). Phase 1 is complete as soon as empirical facts and candidate abstraction levels
  are on the table and remaining choices partition into orthogonal single-axis decisions: lock any
  axis `S3` settles unambiguously in prose straight into `approved_decisions` (`0` confirmation
  modals) and step only remaining unsettled axes through Phase 2.

### Phase 2 — Decision Briefing & Single-Axis Commitment

Enter Phase 2 directly on already-bounded single-axis forks (including `review-loop`
`resolution_mode == "single_axis_commit"` items) or after Phase 1 framing converges:

1. **Per-Dialog Focused Engineering Exposition (Proportional Depth, Symmetric Honesty):**
   Immediately above **each** individual `ask_question` dialog (never batch-printing `2..N`
   briefings turns earlier and firing bare zero-prose follow-up modals that force `S3` to scroll
   up), present clear top-level Markdown in whatever natural layout reads cleanest (prose, bullets,
   compact table, or `2–6` line code/config specimen—never a `2–4` sentence summary cap and never a
   forced matrix on trivial binary mirrors):
   - Scale operational-mechanics detail (_what changes on disk, who/what runs it, runtime/CI
     behavior_) proportionally to the decision's real causal surface area, while keeping the Phase 0
     change ledger visible on the opening handoff.
   - Distinguish provable `S0` mechanical facts from `S3` architectural preference.
   - Present **symmetric substantive upsides and downsides across ALL options** (never listing
     downsides only on `(Recommended)` or reducing alternatives to 1-clause straw-man summaries),
     plus explicitly **what `(Recommended)` sacrifices**.
2. **Pure Single-Axis Causal Stepping:**
   - Decide strictly `1` unbundled axis per `ask_question` call in root-first causal order, silently
     pruning downstream children rendered moot by an upstream choice.
   - **Two-Track `"Accept + Side-Question"` advance:** When `Other` pairs explicit assent with a
     follow-up question (`"1 sounds good—how does this interact with X?"`), lock the choice into
     `approved_decisions`, answer thoroughly, and print the next item's focused briefing right above
     the next dialog without re-asking the settled item.

## 4. Antigravity Host UI & Hook Adapter (`ask_guard.py` & Wakeup Bridge)

This adapter isolates Antigravity- and model-specific tool mechanics from the portable alignment
protocol above:

- **Deterministic `PreToolUse` Enforcement (`.agents/hooks.json` -> `scripts/ask_guard.py`):** Every
  `ask_question` payload must satisfy pure decidable structural bounds:
  - Exactly `1` question (`len(questions) == 1`) with `is_multi_select: false`.
  - Single-line `question` (`12..260` chars) with at most `1` `?` outside backtick code spans.
  - `2..4` distinct single-line `options` (`3..240` chars, `0` embedded `?` outside backticks, no
    manual `"Other"`, no bare `Yes`/`No` pairs), with `(Recommended)` leading `options[0]` only.
  - Zero structural multi-axis bundling across `question` and `options`: no paired markers
    (`part 1`/`part 2`, `(1)`/`(2)`, `(a)`/`(b)`, `[1]`/`[2]`), no top-level `;` clause chains
    outside code spans and parenthetical/bracketed qualifiers, and no `2x2` Cartesian option
    matrices.
- **Top-Level Briefing Visibility & Per-Dialog Wakeup Bridge:**
  - Never bury pre-dialog briefings inside artifact files where consecutive tool calls collapse into
    sub-prompt accordions, and never print a duplicate `- **Option A (Recommended):** ...` Markdown
    radio menu in chat.
  - On models where emitting visible chat prose terminates decoding before `tool_calls` (such as
    Gemini 4 Carbon), never arm a dialog timer during Phase 1 open framing; once Phase 2 applies,
    run these three micro-steps before **each** individual dialog:
    1. Arm a one-shot
       `schedule(DurationSeconds=3, Prompt="Invoke ask_question now without extra wakeup text.")`
       with zero prose.
    2. Emit that specific decision's focused top-level Markdown briefing ending with
       `"Opening the decision dialog now..."` and end the turn.
    3. On the timer wakeup, invoke `ask_question` immediately with **zero extra chat text on that
       wakeup turn** (leaving Step 2's briefing directly above the dialog without re-triggering
       prose `<end_of_turn>`).
