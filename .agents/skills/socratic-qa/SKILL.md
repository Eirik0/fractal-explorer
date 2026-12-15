---
name: socratic-qa
description: >-
  S2 <-> S3 architectural alignment and single-axis decision protocol: S0 empirical ground-truth
  pre-flight, concise 1-sentence aggregate summary for auto-applied mechanical work (calling out
  only non-obvious behavioral/contract fixes), modal-free pauses strictly for SPEC_CONFLICT blocks
  or open user questions, default auto-opened 1-axis ask_question dialogs directly below
  S0-grounded framing + symmetric trade-off briefings, and an isolated Antigravity Host Adapter
  (shared single_axis.py + ask_guard.py + schedule wakeup bridge). Use whenever framing or
  resolving architectural, UX, scope, review-loop needs_decision, or spec-conflict choices.
---

# `S2 <-> S3` Architectural Alignment & Single-Axis Decision Protocol

This skill defines the modular `S2 <-> S3` alignment boundary across upfront design,
mid-implementation `SPEC_CONFLICT` escalation, and post-review triage so `S0`, `S1`, and `S2`
converge on `S3` architectural understanding—never pressuring `S3` into opaque menus, dumping noisy
mechanical line-item logs, or forcing manual _"ask me questions"_ round-trips—while keeping the
alignment module portable across repositories and agent hosts.

## 1. Narrow-Waist `S2 <-> S3` Interface Contract (Modularity & Protocol Isolation)

Callers (`AGENTS.md`, `.agents/skills/git-workflow/SKILL.md`, and
`.agents/skills/review-loop/SKILL.md`) couple strictly to this three-point boundary while all
internal phase routing, shared single-axis validation (`scripts/single_axis.py`), and host UI
mechanics stay encapsulated inside `.agents/skills/socratic-qa/`:

1. **Inputs:** Disk-verified `S0` empirical ground truth + summary of auto-applied mechanical work +
   non-dominated design tension or `SPEC_CONFLICT` (from upfront task analysis, mid-implementation
   verification, or `review-loop` `needs_decision` packets).
2. **Phase Routing (`Phase 0` / `Phase 1` / `Phase 2`):**
   - **Phase 0 (Transparent Auto-Execution, `0` modals):** Auto-apply strictly `S0..S2`-dominated
     mechanical work and report a concise `1`-sentence aggregate count/scope summary (calling out
     individual items only when they alter non-obvious runtime, CI, or contract behavior).
   - **Phase 1 (Modal-Free Halt — `SPEC_CONFLICT` & Open Questions Only, `0` modals):** Pause in
     plain text without opening a modal **only** when a genuine `SPEC_CONFLICT` blocks defining
     valid concrete options or when `S3` asks exploratory questions in chat.
   - **Phase 2 (Default — Framing Briefing & Auto-Opened Single-Axis Commitment):** Print a focused,
     `S0`-grounded framing and symmetric pros/cons briefing directly above **each** `ask_question`
     dialog and **open Decision 1's dialog automatically** on that same turn, stepping `1` unbundled
     axis at a time (relying on `ask_question`'s built-in `Other` input whenever `S3` wants to
     challenge the frame or ask a side-question).
3. **Outputs:**
   - Monotonic `approved_decisions` ledger entries
     (`"Chosen: X (Rejected: Y — do not re-propose Y)"`), capturing explicit `S3` choices from
     `ask_question` selections and plain-text alignment.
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

## 3. Execution Phases (`Phase 0` -> `Phase 1` / `Phase 2`)

### Phase 0 — Transparent Auto-Execution (`0` Modals, Concise Aggregate Summary)

- **Dominated mechanical work (`0` modals):** Do not open dialogs when one choice strictly dominates
  under `S3 Approved Decisions` > `S0 Static Verifiers/Tests` > `AGENTS.md` architecture and
  performance laws > `Local DRY`, with zero UX, scope, public/wire contract, or subsystem trade-off.
  Never classify config/version carve-outs, threshold relaxations, dependency additions, or
  behavioral workarounds as `"dominated"`. Always pause locally after `just check` without
  `"Ready to commit / proceed?"` confirmation dialogs.
- **Concise Aggregate Summary (Zero Mechanical Line-Item Bloat):** When reporting auto-applied
  mechanical edits or `review-loop` `auto_fix` items ahead of a decision briefing or at the final
  local stop, print a **single concise aggregate count/scope sentence** (calling out an individual
  item only when it alters non-obvious runtime, CI, or contract behavior). Never dump a
  1-line-per-item chat ledger of routine doc, test, lint, or dead-code `auto_fix` edits—`git log -p`
  and the `run_workflow` step log already hold the full mechanical diff.

### Phase 1 — Modal-Free Halt (`SPEC_CONFLICT` & Open User Questions Only, `0` Modals)

Pause in plain-text dialogue without calling `ask_question` **only** when one of these two
conditions holds:

1. **Unresolvable `SPEC_CONFLICT`:** Disk-verified `S0` facts, compiler rules, or runtime behavior
   directly contradict a mandatory requirement in a prompt or specification such that valid concrete
   options cannot be framed without first clarifying intent (halt and surface the conflict openly
   rather than smuggling a workaround).
2. **Open Exploratory User Questions:** `S3` asks open architectural or diagnostic questions in chat
   without requesting immediate execution; answer grounded in `S0` facts with symmetric pros/cons
   (and if actionable design forks follow directly from `S3`'s feedback, proceed straight into Phase
   2's first `ask_question` dialog rather than requiring an extra _"ask me questions"_ turn).

### Phase 2 — Default Framing Briefing & Auto-Opened Single-Axis Commitment

Enter Phase 2 **automatically** on all upfront architectural/UX/scope decisions (including
multi-axis designs) and all surviving `review-loop` `needs_decision` items (both
`"single_axis_commit"` and `"open_frame"`—decomposing any multi-axis or open-framed item into
sequential 1-axis decisions):

1. **Per-Dialog Focused Engineering Exposition (Proportional Depth, Symmetric Honesty):**
   Immediately above **each** individual `ask_question` dialog (never batch-printing `2..N`
   briefings turns earlier and firing bare zero-prose follow-up modals that force `S3` to scroll
   up), present clear top-level Markdown in whatever natural layout reads cleanest (prose, bullets,
   compact table, or `2–6` line code/config specimen—never a `2–4` sentence summary cap and never a
   forced matrix on trivial binary mirrors):
   - Challenge flawed root assumptions when relevant and scale operational-mechanics detail (_what
     changes on disk, who/what runs it, runtime/CI behavior_) proportionally to the decision's real
     causal surface area.
   - Distinguish provable `S0` mechanical facts from `S3` architectural preference.
   - Present **symmetric substantive upsides and downsides across ALL options** (never listing
     downsides only on `(Recommended)` or reducing alternatives to 1-clause straw-man summaries),
     plus explicitly **what `(Recommended)` sacrifices**.
2. **Auto-Opened Single-Axis Causal Stepping:**
   - Open Decision 1's `ask_question` dialog **automatically on the same turn** right below its
     briefing (relying on `ask_question`'s built-in `Other` free-text input whenever `S3` wants to
     challenge the framing, propose a hybrid, or ask a side-question).
   - Decide strictly `1` unbundled axis per `ask_question` call in root-first causal order, silently
     pruning downstream children rendered moot by an upstream choice, and locking any axis `S3`
     settles unambiguously in prose straight into `approved_decisions` (`0` confirmation modals).
   - **Two-Track `"Accept + Side-Question"` advance:** When `Other` pairs explicit assent with a
     follow-up question (`"1 sounds good—how does this interact with X?"`), lock the choice into
     `approved_decisions`, answer thoroughly, and print the next item's focused briefing right above
     the next dialog without re-asking the settled item.

## 4. Antigravity Host UI & Hook Adapter (`single_axis.py`, `ask_guard.py`, & Wakeup Bridge)

This adapter isolates Antigravity- and model-specific tool mechanics and exposes the single shared
modal validator (`scripts/single_axis.py`) imported directly by both `scripts/ask_guard.py` (via
`sys.path[0]` under `python -S`) and `review-loop` (`arbiter/arbitrate.py`):

- **Deterministic `PreToolUse` Enforcement (`.agents/hooks.json` -> `scripts/ask_guard.py` ->
  `scripts/single_axis.py`):** Every `ask_question` payload must satisfy pure decidable structural
  bounds:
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
    Gemini 4 Carbon), run these three micro-steps before **each** individual Phase 2 dialog:
    1. Arm a one-shot
       `schedule(DurationSeconds=3, Prompt="Invoke ask_question now without extra wakeup text.")`
       with zero prose.
    2. Emit that specific decision's focused top-level Markdown briefing ending with
       `"Opening the decision dialog now..."` and end the turn.
    3. On the timer wakeup, invoke `ask_question` immediately with **zero extra chat text on that
       wakeup turn** (leaving Step 2's briefing directly above the dialog without re-triggering
       prose `<end_of_turn>`).
