# Backlog & Exploratory Ideas

Unscheduled feature ideas, exploratory enhancements, and agentic workflow concepts parked outside [ROADMAP.md](ROADMAP.md) so
active milestone phases stay focused. Promote items into an active roadmap only when ready to schedule implementation.

---

## Feature & Numerical Ideas

- **Seam-free annular fractal zoom video generation:**
  - Render outer-75% annular over-sampled (`>= 4x` per axis) `(iter, frac, log_de, normal)` keyframes (**paged/streamed to disk
    on native 64-bit `fractal_server` / `fractal_gpu` and capped to `<= 1080p` on `wasm32` to stay within `4 GiB`**),
    **evaluate DE/3D shading per sub-pixel at each video frame's `scale_inv(t)` before linear-RGB downsampling**, and export
    PNG sequences or pipe raw frames to `PATH`-resolved `.exe` `ffmpeg` (**never searching `CWD` on Windows**, sanitizing
    non-`-` output paths, and draining `stderr` concurrently with strict zero-WS-arg security).
- **Extreme deep zoom past `10^-20,000` (overflow-safe 64-bit NTT `BigFloat`):**
  - Extend `fractal_math::BigFloat` with pure-integer 64-bit Number-Theoretic Transform (NTT) multiplication ($p = 2^{64} -
    2^{32} + 1$ over 16-bit split words up to $N = 65,536$, or 3-prime CRT)—pairing with Phase 8's pinned-Window-0 and
    checkpoint orbits, BLA skip tables, and hex/base64url share payloads to scale past `10^-20,000`–`10^-100,000`.
- **Meromorphic rational AST deep-zoom perturbation:**
  - Extend `fractal_formula` with cancellation-free rational quotient cross-differences ($P(z, c) / Q(z, c)$), pole/zero chart
    switching, and critical-point reference anchors _(omitting invalid directional bailouts on essential singularities of
    `exp`/`sin`/`cos`)_.

---

## UX & Visualization Ideas

- **Revisit work-stealing split & section-completion overlay design:**
  - Re-evaluate how `FrameState` (`render/frame.rs`), `server/frame_encoder.rs`, and `OverlayRenderer`
    (`worker/overlay.renderer.ts`) track, stream, and visualize active worker regions, split seams, cropped strips, and
    completed tiles—exploring cleaner telemetry representations or alternative visual treatments alongside progressive passes.

---

## Agentic Workflow & Tooling Ideas

- **Two-layer `review-loop` (retrospective anti-pattern memory + macro architecture critic):**
  - **Past-conversation retrospective:** Audit prior conversation transcripts where human feedback caught architectural drift
    after `review-loop` passed, distilling recurring anti-patterns (e.g., `CartesianSpace` pixel-size coupling, parallel scalar
    recurrences, premature Phase `N+2` scaffolding) into permanent zero-token-cost rules in `AGENTS.md` or domain skills.
  - **Opt-in / end-of-phase Layer 2 ("Zero-Base Architecture & Trajectory Critic"):** Add a checklist-free zoomed-out review
    mode for milestone or crate-boundary branches that inspects only module trees, public API surfaces, `AGENTS.md`'s 4 laws,
    and the next `ROADMAP.md` phase—returning `<= 3–5` high-leverage Socratic simplification/boundary questions
    (`needs_decision`) without duplicating Layer 1's line-level checklist checks.
- **Iterative Roadmap Loop (on-demand planning workflow):**
  - Explore a multi-lens roadmap authoring and critique workflow (dependency ordering, scope cuts, hot-path/numerical
    soundness, and cross-phase rework prevention) if future multi-phase technical roadmaps warrant dedicated automation.
- **Targeted `PreToolUse` safety hooks (`.agents/hooks.json`):**
  - Evaluate a minimal standard-library Python `PreToolUse` guardrail on `run_command` (`"force_ask"` before `git push` or
    `gh pr create`, `"deny"` on `git commit` while on `main`), deliberately avoiding `PostToolUse` formatter/linter hooks or
    `PreInvocation` reminders that add per-step latency and duplicate `make fix` / `make check`.
