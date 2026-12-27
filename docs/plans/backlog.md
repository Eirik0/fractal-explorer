# Backlog & Exploratory Ideas

Unscheduled feature ideas, exploratory enhancements, and agentic workflow concepts parked outside
[`roadmap.md`](roadmap.md) so active milestone phases stay focused. Promote items into an active
roadmap only when ready to schedule implementation.

**Documentation lifecycle:** Git commits and PR descriptions own historical "what/why";
`docs/style/`, `.agents/skills/`, and `.agents/review_overlay.md` own living invariants;
[`roadmap.md`](roadmap.md) owns upcoming work, downstream divergence notes, the transient
`## Next S0 / S2 Maintenance PR` queue (omitted when empty), and 2-stage pruned `[x]` completions;
`backlog.md` deletes items on promote, ship, or obsolescence.

---

## Feature & Numerical Ideas

- **Full-HUD Zen mode (`H` shortcut + touch restore):**
  - Hide all non-critical HUD chrome (top-left triggers, `?` help button, and the bottom status bar)
    together for unobstructed full-bleed fractal viewing via an `H` keyboard shortcut (with a
    discreet corner tap/restore affordance on touch devices and an unobtrusive hint toast on entry),
    while still surfacing critical reconnect or single-threaded fallback notices whenever active.
- **Dynamic / adaptive maximum iterations:**
  - Evaluate automatic iteration scaling once Phase 5 (`16 B/px` `1x` cache) and Phase 9
    (`BigFloat` + BLA deep zoom past `10^-15`, where frames can span `10k..50M+` iterations)
    land—comparing zero-extra-RAM coarse-pass empirical feedback (raising the effective iteration
    budget before `1x` + `FloodFill`/`MarianiSilver` lock in interior skips whenever
    `max_escaped_iter` approaches the current cap) against progressive trapped-orbit deepening
    (saving paused `(zx, zy)` states or extending Phase 9 reference orbits), avoiding fragile
    zoom-only `f(span)` formulas that poorly estimate low-period minibrots vs. dense spirals and
    Golden-Mean Siegel Disks.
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
    CRT)—pairing with Phase 9's pinned-Window-0 and checkpoint orbits, BLA skip tables, and
    hex/base64url share payloads to scale past `10^-20,000`–`10^-100,000`.
- **Meromorphic rational AST deep-zoom perturbation:**
  - Extend `fractal_formula` with cancellation-free rational quotient cross-differences ($P(z, c) /
    Q(z, c)$), pole/zero chart switching, and critical-point reference anchors _(omitting invalid
    directional bailouts on essential singularities of `exp`/`sin`/`cos`)_.

---

## Agentic Workflow & Tooling Ideas

- **Full Rust `S0` CI & incremental Target-DAG runner unification (`tarski_ci` + `tarski run`):**
  - Port `tools/ci/{config,detect,generator,gate}` into a dedicated zero-AST `tarski_ci` crate
    (`toml` + `serde_json` only, keeping GitHub Actions Stage-0 `determine-which-jobs` and
    `if: always()` `ci-gate` fast to compile and immune to `tarski_core` AST parser compile errors)
    and port the content-addressed incremental Target-DAG executor (`tools/tasks/check/`) into
    `tarski run` (`check` / `fix`) for `< 20 ms` zero-Python startup and single-`RepoVfs` in-process
    `S0` domain execution.
  - **Hierarchical Subproject Manifests (`<subdir>/project.toml`):** Once `tarski_ci` unifies Python
    Stage-0 CI and Rust `tarski_core` manifest parsing into a single Rust reader, co-locate
    subproject-owned directory-relative `[[targets]]`, `[[contracts]]`, `[release]` metadata, and
    local `[naming]` rules into `<subdir>/project.toml` (for example under `tools/tarski/`,
    `tools/vscode-tarski/`, and `fractal-explorer-ui/`) to shrink root `project.toml` and keep
    subprojects self-contained for framework extraction. Enforce **strict root-owned anti-ratchet
    governance**: child `project.toml` manifests may declare local targets/contracts and add or
    contextually remap non-empty `[naming]` rules (migrating root `[[naming.scoped]]` blocks
    verbatim), while structural ceilings (`max_file_lines`, `max_file_bytes`, `max_dir_stems`,
    `[[thresholds]]`), `tarski_waivers.toml`, and `[topology.s1_crate_allowed_deps]` remain strictly
    root-owned so subdirectories can never self-waive.
- **Conflict-free hybrid semantic IDE highlighting (`tarski` + `vscode-tarski`):**
  - Layer three zero-conflict highlighting tiers inside the VS Code extension without overriding
    `rust-analyzer`, TypeScript, or Pylance type-aware coloring (since VS Code picks only one
    winning `DocumentSemanticTokensProvider` per document):
    1. **Tier-1 TextMate injection grammar (`contributes.grammars` + `"injectTo"`):** zero-latency
       fallback coloring for `proof-ref: <id>#<slug>` theorem pills, `// SAFETY:` headers, and
       `**Symbols:**` bindings before the LSP boots.
    2. **Tier-2 LSP Editor Decoration overlays (`tarski/semanticOverlays`):** keystroke-synced
       `TextEditorDecorationType` overlays on `.rs`, `.ts`, and `.py` distinguishing verified vs.
       dangling `proof-ref:` pills, resolved vs. unresolved `**Symbols:**`, `// SAFETY:` /
       `#[target_feature]` hot-path quarantine zones, and stratum boundary imports with `0%`
       conflict against language-server semantic tokens.
    3. **Tier-3 native `textDocument/semanticTokens/full` on `tarski`-owned / non-competing files:**
       workspace-aware semantic tokens for `project.toml`, `tarski.toml`, `.github/ci.toml`,
       `tarski_waivers.toml` (rule IDs and target references inside `deps = [...]`), `.css` (local
       vs. cross-file vs. undefined `var(--*)`, Recess properties), `.html`, and `.md`.
- **Native `tarski_core` verifier expansions:**
  - **Semantic Markdown linter (`MD*` rules, retiring `rumdl`):** Implement the `18–20`
    non-formatter semantic Markdown checks (heading hierarchy, duplicate/invalid heading anchors,
    fenced code language tags, empty links/images, and table column counts) natively in
    `tarski_core::lang::markdown`—paired with `oxfmt` for Markdown formatting—to retire external
    `rumdl` (keeping external `tombi` for TOML formatting/SchemaStore validation and `cspell` for
    dictionary-backed spellchecking).
  - **Targeted high-ROI `lang::css` checks (`stylelint` parity):** Add `css-empty-block`, unknown
    `@at-rule` / `:pseudo-class` validation, vendor-prefix hygiene, and curated enum-property value
    checks (`display`, `position`, `flex-direction`, `overflow`, `box-sizing`, `visibility`,
    `pointer-events`, `user-select`, `text-align`, `white-space`) in zero-dep Rust without building
    a full W3C shorthand value-grammar or specificity engine.
  - **Polyglot cross-file import-cycle parity (`py-import-cycle`, `ts-mod-cycle`):** Reuse
    `tarjan.rs` and Phase 5b's single-parse `FileFacts.imports` over Python and TypeScript static
    imports (honoring `TYPE_CHECKING` guards) so all three languages enforce zero-cycle module
    graphs natively and in real-time LSP diagnostics (`test-support-dag` and
    `test-no-cross-test-import` across Rust, TypeScript, and Python are scheduled in
    [`roadmap.md`](roadmap.md) Phase 5b).
  - **Rust back-pressure guard:** Add `rust-no-unbounded-channel` (banning unbounded
    `mpsc::channel()` / `unbounded_channel()` in production code) into `lang/rust/safety.rs`.
  - **Functional-Core purity & subprocess quarantine:** Add declarative `tarski.toml` path-glob
    rules `pure-core-no-ambient-io` (banning ambient `std::fs`/`std::net`/`std::process`/
    `std::env`/wall-clock calls in pure Rust crates and `Date.now`/`fetch`/DOM globals in pure TS
    core layers) and `subprocess-boundary` (quarantining `Command::new` / `subprocess.run` and
    banning `shell=True` outside declared shell-boundary modules).
  - **Test assertion quality guard:** Add `test-must-assert` across Rust, TypeScript, and Python
    (flagging tests with zero assertions or `assert_*`/`verify_*`/`check_*` helper calls).
- **Bounded `proptest` invariant suites for `tarski_core`:**
  - If/when adding `proptest` to `tools/tarski` dev-dependencies is desired later, add bounded
    (`ProptestConfig::with_cases(1..=64)`) property suites covering the subword tokenizer,
    `ByteSpan` UTF-8 boundary slicing, `RepoPath` normalization/validation, and `tarski fix`
    fixed-point idempotency (parked to keep zero extra crates in `tools/tarski/Cargo.lock`).
- **On-demand lockfile release-age cooldown verifier (`tools/tasks/check_cooldown.py`):**
  - Add a standalone helper script (invoked on demand during `dependency-upkeep` upgrades, outside
    offline `just check`) that queries crates.io, npm, and PyPI release timestamps against modified
    `Cargo.lock`, `package-lock.json`, and `uv.lock` entries to verify the `>= 7`-day cooldown
    mechanically.
- **Standalone drop-in polyglot monorepo framework extraction (`tarski`):**
  - Once the `S0` static verification, LSP, `.vsix`, and CI Target-DAG engine (`tools/tarski`,
    `tools/vscode-tarski`, `tools/ci`, `tools/tasks`) has battle-tested further across
    `fractal-explorer`, package it alongside the `S2` agentic skills/hooks/`review-loop` and root
    linter configurations as a drop-in baseline monorepo template (or standalone `tarski`
    repository) for complex sibling projects (such as board-game engine and game-template rewrites)
    requiring only a project-local declarative `project.toml` manifest.
- **Multi-agent host adapter (`Antigravity`, `Claude Code`, & multi-host CLI agents):**
  - Decouple the four `S2` Antigravity host seams so the verification and alignment workflow runs
    natively across Claude Code and CLI coding agents from a single `.agents/` source of truth:
    1. **Workspace discovery shims:** Add a 1-line `@AGENTS.md` pointer in `CLAUDE.md` and a
       declarative host-config bridge exposing `.agents/skills/*` to `.claude/` without duplicating
       `SKILL.md` files.
    2. **Dual-protocol `PreToolUse` hook boundary:** Extend `git_guard.py` and `ask_guard.py` to
       auto-detect Antigravity (`"toolCall"` -> `{"decision", "reason"}`) vs. Claude Code
       (`"tool_name"` / `"tool_input"` on `"Bash"` and `"AskUserQuestion"` ->
       `{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision", ...}}`) over
       their shared `evaluate_command()` and `evaluate_questions()` cores.
    3. **Host-neutral skill & shell guidance:** Scope Windows PowerShell 5.1 command-chaining notes
       and Gemini `schedule` wakeup micro-steps strictly to their host environments while mapping
       Claude Code's `AskUserQuestion` (same-turn prose + dialog), `Agent` (`Explore`), and POSIX
       `bash` shells.
    4. **CLI `review-loop` subagent driver:** Add a `python -m review_loop` CLI (`prepare` /
       `finalize` plus optional parallel `claude -p --json-schema` or CLI `--output-schema` fan-out)
       reusing Stage-0 `tarski digest`, Stage-1 rubric slicing, and Stage-2 arbitration outside
       Antigravity's `run_workflow` sandbox.
- **Iterative Roadmap Loop (on-demand planning workflow):**
  - Explore a multi-lens roadmap authoring and critique workflow (dependency ordering, scope cuts,
    hot-path/numerical soundness, and cross-phase rework prevention) if future multi-phase technical
    roadmaps warrant dedicated automation.
- **Streamlined & OS-contained agent approval architecture (`just check` & `run_workflow`):**
  - Design an OS-hardened, low-friction approval workflow for local verification and `review-loop`
    runs without introducing false-security file-diff hooks or machine-local `~/.gemini/config/`
    drift:
    1. **OS containment over string allowlists:** `just check` executes four mutable workspace code
       surfaces (`justfile`/`.cargo/config.toml`, `tools/tarski` host binary + Rust unit/doc tests,
       Python `tools/**` + `pytest`, and Vite/Oxlint + `node --test`), including newly edited
       `*_test.*` bodies on every coding turn—so true `"Always Allow"` safety requires OS-level
       containment (such as Antigravity's Windows 11 24H2+ AppContainer Terminal Sandbox
       `proceed-in-sandbox` with offline network policy) rather than restrictive-only workspace
       `PreToolUse` hooks.
    2. **First-class `run_workflow` entrypoint scoping:** Evaluate replacing the inline 6-line
       `host_bridge.run_review_via_uv(globals())` `Script` snippet with a declarative
       `workflow.json` and linter-isolated `ScriptPath` entrypoint once Antigravity supports
       per-workflow permission grants without requiring top-level `await` inside
       `basedpyright`/`pytest`-checked package modules.
- **Verification & `review-loop` workflow friction reductions:**
  - **Worker-boundary `structuredClone` & interactive DevTools debugging:** Keep explicit
    `MessageChannel` / `structuredClone` tests on every Worker message boundary (catching
    non-cloneable payloads such as unshared `WebAssembly.Memory` in fast `node --test` runs); the
    deterministic headless browser E2E smoke suite is scheduled in [`roadmap.md`](roadmap.md) Phase
    4 (Tier-2 `just check-deep` + Linux CI on UI/Wasm PRs).
