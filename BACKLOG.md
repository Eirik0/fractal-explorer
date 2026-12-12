# Backlog & Exploratory Ideas

Unscheduled feature ideas, exploratory enhancements, and agentic workflow concepts parked outside
[ROADMAP.md](ROADMAP.md) so active milestone phases stay focused. Promote items into an active
roadmap only when ready to schedule implementation.

---

## Feature & Numerical Ideas

- **Seam-free annular fractal zoom video generation:**
  - Render outer-75% annular over-sampled (`>= 4x` per axis) `(iter, frac, log_de, normal)`
    keyframes (**paged/streamed to disk on native 64-bit `fractal_server` / `fractal_gpu` and capped
    to `<= 1080p` on `wasm32` to stay within `4 GiB`**), **evaluate DE/3D shading per sub-pixel at
    each video frame's `scale_inv(t)` before linear-RGB downsampling**, and export PNG sequences or
    pipe raw frames to `PATH`-resolved `.exe` `ffmpeg` (**never searching `CWD` on Windows**,
    sanitizing non-`-` output paths, and draining `stderr` concurrently with strict zero-WS-arg
    security).
- **Extreme deep zoom past `10^-20,000` (overflow-safe 64-bit NTT `BigFloat`):**
  - Extend `fractal_math::BigFloat` with pure-integer 64-bit Number-Theoretic Transform (NTT)
    multiplication ($p = 2^{64} - 2^{32} + 1$ over 16-bit split words up to $N = 65,536$, or 3-prime
    CRT)—pairing with Phase 8's pinned-Window-0 and checkpoint orbits, BLA skip tables, and
    hex/base64url share payloads to scale past `10^-20,000`–`10^-100,000`.
- **Meromorphic rational AST deep-zoom perturbation:**
  - Extend `fractal_formula` with cancellation-free rational quotient cross-differences ($P(z, c) /
    Q(z, c)$), pole/zero chart switching, and critical-point reference anchors _(omitting invalid
    directional bailouts on essential singularities of `exp`/`sin`/`cos`)_.

---

## UX & Visualization Ideas

- **Revisit work-stealing split & section-completion overlay design:**
  - Re-evaluate how `FrameState` (`render/frame.rs`), `server/frame_encoder.rs`, and
    `OverlayRenderer` (`worker/overlay.renderer.ts`) track, stream, and visualize active worker
    regions, split seams, cropped strips, and completed tiles—exploring cleaner telemetry
    representations or alternative visual treatments alongside progressive passes.

---

## Agentic Workflow & Tooling Ideas

- **Standalone drop-in polyglot monorepo framework extraction:**
  - Once `SG-2c` (two-phase `S2 <-> S3` Socratic alignment), `SG-2d` (repo-agnostic `S0` Declarative
    Target-DAG, Stage-0 `S0` barrier, and zero-project-literal portability), and `SG-3` are
    battle-tested across `fractal-explorer`, package the zero-dependency `S0` static verification /
    CI target-graph engine (`tools/repo_lint`, `tools/py_repo_lint`, `tools/ci`, `tools/linters`),
    `S2` agentic skills/hooks/`review-loop`, and root linter configurations as a drop-in baseline
    monorepo template (or standalone framework repository) for complex sibling projects (such as
    board-game engine and game-template rewrites) requiring only a project-local declarative `.toml`
    manifest.
- **Zero-dependency `repo_lint lsp` server & internal VS Code `.vsix` diagnostics extension:**
  - Add a ~120-line `Content-Length` JSON-RPC 2.0 `stdio` `lsp` subcommand to `tools/repo_lint`
    (reusing `serde_json` + in-memory `syn` / `oxc_parser` / `pulldown-cmark` checks and optional
    `tools.py_repo_lint` checks on open/save) paired with a zero-npm-dependency ~80-line VS Code
    client packaged locally via Python `zipfile` into `.vsix`, surfacing live IDE squiggles for
    `repo_lint` and `py_repo_lint` rules alongside `oxc.oxc-vscode` (`project/*`).
- **Iterative Roadmap Loop (on-demand planning workflow):**
  - Explore a multi-lens roadmap authoring and critique workflow (dependency ordering, scope cuts,
    hot-path/numerical soundness, and cross-phase rework prevention) if future multi-phase technical
    roadmaps warrant dedicated automation.
