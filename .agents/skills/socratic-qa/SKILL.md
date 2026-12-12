---
name: socratic-qa
description: >-
  Adaptive multi-persona Socratic self-interrogation, proportional natural-prose pre-dialog
  trade-offs, 1-subitem-at-a-time causal ask_question stepping, fresh-context read-only research
  pre-flights, and PreToolUse ask_guard.py enforcement. Use before calling ask_question on
  architectural, UX, scope, review-loop needs_decision, or workflow choices.
---

# Adaptive Socratic Self-Interrogation & Atomic `ask_question` Workflow

This skill governs how architectural, UX, scope, and workflow questions are challenged and presented
so the user always gets sharp multi-angle critical context, honest trade-offs scaled to the stakes,
and an already-falsified recommendation **before** the `ask_question` dialog opens—and can decide
one specific sub-item at a time on the first pass.

## 1. Fewer, Highly Specific Questions (`1` Sub-Item per Dialog)

- **Auto-execute dominated engineering fixes (`0` dialogs):** Never call `ask_question` when one
  design strictly dominates under `S3 Approved Decisions` > `S0 Determinism` > `Hot-Path Sympathy`
  (`AGENTS.md` §1 & Law 2) > `Functional Core / Single Owner` (Laws 1 & 3) &
  `Phase N+1 Trajectory` > `Local DRY` with zero UX, scope, wire/public contract, or dependency
  trade-off. In multi-item lists, apply uncontested fixes automatically and ask only the genuine
  trade-off.
- **Pause locally after `just check` (`0` dialogs):** Never pop _"Ready to commit / proceed to Phase
  N+1?"_ confirmation dialogs—always pause locally for diff inspection.
- **Step dependent sub-items one at a time (`.agents/hooks.json` -> `ask_guard.py`):** Ask strictly
  `1` specific, single-axis question per `ask_question` call (`2..4` single-line options,
  `(Recommended)` on `options[0]` only, `is_multi_select: false`). Step causal dependencies
  root-first and silently drop moot downstream sub-items.
- **Fresh-context read-only pre-flight (`>= 2` forks or `>= 4` files outside `review-loop`):** When
  multi-file exploration is needed before asking questions, delegate exploration to **one**
  read-only `research` subagent returning compact notes in memory so raw file reads never pollute
  the main conversation context.

## 2. Five Critical Personas Before Binding `(Recommended)` (Defeat Minimum-Diff Bias)

Default LLM heuristics routinely pick timid local patches or over-engineered bureaucracy while a
cleaner, more general option is actually superior. Before choosing `(Recommended)`, interrogate your
tentative choice through **whichever of these five critical lenses actually have teeth on the
problem**—and **flip `(Recommended)`** whenever an alternative wins:

1. **Radical Skepticism & Zero-Base Deletion:** _Is this even a good idea? What is the fatal flaw
   here, and can we delete the concept or eliminate the problem by construction instead of adding
   machinery, flags, or ceremony?_
2. **First-Principles Generality & Epistemic Honesty:** _What is mathematically or mechanically
   provably best vs. unknowable or subjective ergonomic taste (stating that distinction explicitly)?
   Does a general structural solution (`ast.parse`, sum types, `tsc -b`/Cargo DAG seams, clean
   module Separation of Concerns) beat a regex, waiver, or neighbor-stuffing patch?_ **Never treat
   `10–40` extra lines of clean, readable code or `3–4` config lines as a downside.**
3. **Adversarial Red-Team & Edge-Case Breaking:** _How does each candidate fail under real
   concurrency, numerical (`f64` ULP / `NaN` / software-FMA), OS/encoding (non-UTF-8 `cp1252` pipes,
   Windows file locks, drained `stdin`), or `Local CLI == GitHub CI == VS Code` 4-way parity edge
   cases?_
4. **Trajectory & Horizon Strategist:** _Does any option hinder `ROADMAP.md` `Phase N+1..10` or
   `STYLE_ROADMAP.md`? Can we replace a false binary ("bloat Phase N now vs. lose it forever") with
   a Horizon Split (lean seam in `Phase N` + stretch capability in `BACKLOG.md`)?_
5. **Readability, UX, & Anti-Ceremony:** _Which design leaves the codebase and workflow easiest to
   read, use, and maintain without Rube-Goldberg paperwork?_

## 3. Proportional Pre-Dialog Trade-Offs & Reliable Dialog Trigger

Before every `ask_question` dialog, present concise, natural trade-off context in **top-level chat
Markdown** scaled to the decision's complexity:

1. **Scale Format to the Stakes (No Boilerplate `Pros`/`Cons` Matrices):**
   - **Operational, seam, or workflow forks:** Write `2–4` plain sentences framing the core tension,
     distinguishing provable mechanical facts from preference, and stating honestly what the
     recommended path sacrifices vs. when the alternative(s) win—without repeating mirror-image
     `Pros` and `Cons` sub-bullets across every option.
   - **Multi-axis architectural or UX design forks:** Include a short `2–5` line code/layout
     specimen when seeing concrete syntax clarifies the fork, and use whichever structure reads
     cleanest (natural prose, concise bullets, or a compact comparison table) to surface substantive
     upsides and sacrifices without trivial `10–40` LoC line-count filler.
2. **Reliable `ask_question` Emission (Zero Fake Markdown Radio Menus & `schedule` Wakeup Bridge):**
   Never format the prose as a duplicate `- **Option A (Recommended):** ... / - **Option B:** ...`
   multiple-choice menu or end with conversational turn-closers (`"Reply ..."`, `"Let me know..."`),
   and never bury the context inside an artifact file where tool-call accordions collapse it. On
   models where emitting visible chat prose terminates decoding before `tool_calls` (such as Gemini
   4 Carbon), first arm a one-shot
   `schedule(DurationSeconds=3, Prompt="Invoke ask_question now with zero chat text.")` with zero
   prose, then emit the top-level Markdown context ending with
   `"Opening the decision dialog now..."`, and on the automatic `3 s` timer wakeup invoke
   `ask_question` immediately with **zero accompanying chat text** and concise single-line options.

## 4. Monotonic Ledger & Downward-Stratum Compounding

- **Two-Track `"Accept + Side-Question"` advance:** When `Other` pairs explicit assent with a
  side-question (`"1 sounds good—does this affect X?"`), lock the choice into `approved_decisions`
  (`"Chosen: X (Rejected: Y — do not re-propose Y)"`), answer concisely, and advance without
  re-asking.
- **Downward-stratum compounding:** When an override or `review-loop` `promote_to != "none"` reveals
  a reusable invariant, note one `1–2` line **Compounding Candidate** (`S0` test/lint > `S1`
  type/`assert!` > skill/`checklist.md` > `AGENTS.md`) at the final local diff pause.
