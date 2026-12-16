# Roadmap

Planned engineering upgrades and product milestones for `fractal-explorer`, ordered in **recommended
implementation sequence** so each phase establishes the foundation needed by downstream work with
minimal rework. Each active `Phase N` corresponds to the `0.N.x` release series (bumping
`[workspace.package].version` in `Cargo.toml` to `"0.N.0"` on the first PR of `Phase N`, with CI
stamping `v0.N.0`, `v0.N.1`, … sequentially). Every phase upholds the repository's core principles:
mechanical sympathy on hot paths, zero unnecessary dependencies, strict unidirectional layering, and
always-on deterministic verification. Unscheduled feature ideas, exploratory roadmaps, and workflow
concepts live in [`backlog.md`](backlog.md).

---

## Completed Phases

- [x] **Phase 1 — Live Bug Fixes, Build Hygiene, Localhost Security, & Automated Releases**

---

## Phase 2 — Multilayer Cargo Workspace, SIMD/FMA Policy, Two-Tier Tests, & `tsc -b` UI Split

Enforce unidirectional layering natively via Cargo workspace crates and composite `tsc -b` project
references while establishing standard complex-plane orientation, hardware SIMD/FMA rules,
unidirectional UI state, and two-tier verification.

### Phase 2a — Cargo Workspace, Hardware SIMD Dispatch, & Two-Tier Verification

- [x] **Initial 4-crate Cargo workspace under `crates/**` (growing organically to 7–8 crates):**
  1. `fractal_core` (`cartesian_space`—**flipping screen $+y$ so `+Im(c)` points upward** to
     standard mathematical complex orientation before coordinates are persisted; `palette`;
     `safe_image` with a `1 KiB` `64x64`-tile atomic dirty bitmask and `DirtyTileBatch`; shared
     atomic `TaskControl`) — flat vocabulary exports, zero external dependencies, and zero OS-thread
     or wall-clock calls.
  2. `fractal_engine` (1-level `pub mod {fractals, render}`: unified scalar/SIMD `fractals`, compact
     2-bit-per-cell / `u32`-index `PackedCellGrid`, runtime-agnostic `RenderCoordinator`
     work-stealing and resize/pan/zoom burst-coalescing scheduler, cooperative `YieldBudget`
     time-slice hook for single-threaded hosts, and upcoming shading, strip rendering, and history
     logic) — depends **only** on `fractal_core` (plus `fractal_math` and `fractal_formula` in
     Phases 8–9; zero `serde`, `serde_json`, `axum`, `tokio`, `rust_embed`, host PNG codecs,
     `std::thread::spawn`, or `Instant::now()`, taking injected monotonic timestamps).
  3. `fractal_state` (1-level `pub mod wire` — pure `serde` + `serde_json` wire DTOs and fallible
     `TryFrom` untrusted input-validation adapter crate depending on `fractal_core` and
     `fractal_engine`, zero `tokio` or `axum`), shared DRY across `fractal_server` and
     `fractal_wasm` (adding `pub mod schema` in Phase 6 alongside persistence and share links).
  4. `fractal_server` (`main.rs`, native `thread_worker`, OS-thread `RenderHandle` + thin `Renderer`
     host loop, OS user-dir storage, streamed PNG exports, and
     `server/{assets,auth,frame_encoder,instance}.rs`) — first-class native 64-bit compute,
     HTTP/WebSocket, and high-RAM/CLI host.
- [x] **Scoped `unsafe_code`, `x86_64` AVX2/FMA + `aarch64` NEON dispatch, & two-tier verification
      gates:**
  - Set workspace `unsafe_code = "deny"` (with `undocumented_unsafe_blocks` and
    `multiple_unsafe_ops_per_block` warnings) while keeping `#![forbid(unsafe_code)]` on
    non-dispatch modules, centralize `[workspace.dependencies]`, move project spelling vocabulary
    into scoped `tools/dictionaries/*.txt` files (+ file-local `// cSpell:words` SIMD intrinsic
    headers), and isolate `< 150` LoC of audited `#[expect(unsafe_code)]` strictly inside
    `fractal_wasm` FFI/TLS glue and `KernelDispatch` (`x86_64` AVX2+FMA `f64x4` and `aarch64` NEON
    `float64x2_t` runtime dispatch paired with macro-unified scalar/scalar-FMA recurrences in
    `fractals/scalar.rs`).
  - Allow `clippy::suboptimal_flops` (where plain `*`/`+` avoids software `libm::fma` calls on
    baseline `x86-64-v1` and `wasm32`), `clippy::cargo_common_metadata` (`publish = false`), and
    `clippy::must_use_candidate` (`unused_results = "warn"` already enforced workspace-wide) in
    `[workspace.lints.clippy]`.
  - Preserve full release LTO (`lto = true`, single code-generation unit), mark cross-crate hot-path
    helpers `#[inline]`, scope `check-embed` to `-p fractal_server`, check workspace intra-doc links
    (`cargo doc --no-deps` under `-D warnings`), add an exhaustive `config_test.py` crate/tsconfig
    path-coverage check, and establish a **two-tier deterministic test harness**: **`just check`**
    (`< 2.0 s` debug `cargo nextest`, unit/contract/bundle smoke) plus **`just check-deep`**
    (`cargo miri test` on `unsafe` FFI/SIMD/atomic modules plus `--release` deep-zoom numerical
    oracles, parser fuzz corpora, and headless `wgpu` shader parity).

### Phase 2b — Style Overhaul, Composite `tsc -b` UI Packages, & `AppStateSnapshot`

- [x] **Style guide, domain proofs, `S0` `repo_lint`, & codebase overhaul:**
  - **Toolchains & formatting (`SG-1`, `SG-2a`):** Exact `X.Y.Z`-pinned `rust-toolchain.toml`
    (`wasm32-unknown-unknown`) + 4-OS prebuilt `mise.toml`/`mise.lock` + `.gitattributes` binary and
    `linguist-generated` rules + fast `cmd.exe` binary-only `justfile` (`just >= 1.57.0`,
    `.venv`-safe `sys._base_executable` `clean-all`) + `uv.lock` + `knip.json` + static
    `[env]`-isolated `cargo-nextest`, followed by the standalone `100`-column formatting sweep
    (`.tombi.toml` `v1.0.0`, `.rumdl.toml` `tables = false`) recorded in `.git-blame-ignore-revs`.
  - **Style corpus, domain proofs, & Stratum `S0` verifiers (`SG-2b`..`SG-2d`):** Five `100`-col /
    `2`-space `docs/style/` guides,
    `docs/proofs/{math_01_ieee754_and_kernels,concurrency_01_atomics_and_tiles}.md`, isolated
    `#![forbid(unsafe_code)]` `tools/repo_lint` + `tools/py_repo_lint` (`repo_lint.toml` +
    transitional `repo_lint_baseline.json`, `--format=agent-jsonl`, function-boundary-stopped TDZ
    3-tier Public-First & Call-DAG Stepdown, co-located `*_test` siblings, `<= 12` general directory
    stems, `100`-col doc fences & `doc-ref:` anchors, PR `check-thresholds`, and `just metrics`),
    two-phase `S2 <-> S3` Socratic alignment (`SG-2c`), and repo-agnostic `S0` Declarative
    Target-DAG + Stage-0 `S0` CI barrier (`SG-2d`).
  - **Frontend `#private` & symmetric `*_api.ts` contracts (`SG-3a`):** `syn`-driven
    `repo_lint emit-contracts` (`protocol_api.ts`, `worker/frame_api.ts`; private `ClientMessage` in
    `wire.rs` + shared golden JSON + `u32`/`NonZeroU32` thread counts), integer-tagged `0..3`
    `src/worker/worker_api.ts` + `worker_transport.ts`, ES2022 `#private` (`PropertyDefinition`s
    above `constructor()`, `project/class-encapsulation`), all 12 type-aware
    `typescript/no-unsafe-*` rules, and `WebWorker` `lib` isolation.
  - **Rust `*_test.rs` siblings, zero-`libm::fma` symbol gate, deterministic 3-language ordering,
    proof parity, & baseline deletion (`SG-3b`):** Universal `snake_case` + `*_test.{rs,ts,py}`
    siblings and `<stem>_test/` suites preserving `fractal_server` `[[bin]]` encapsulation,
    `.clippy.toml` `HashMap` ban, `[profile.release] panic = "abort"` + `[profile.release-symbols]`
    native PE/ELF/Mach-O & `wasm32` `repo_lint check-symbols`, acyclic
    `fractals/{model,simd/lanes}`, `must_use_candidate` + `let_underscore_*` hardening, `just run` /
    `just run-dev` `*args` aliases (`--no-open`), deterministic Rust/TS/Python/config ordering
    (`rust-mod-sorted`, `rust-attr-order`, `PrimaryNew`, 4-band TS fields, `*-constructor-first`,
    `config-sorted`), `no-ambiguous-bool-params` + `rust-split-assert` + `no-nested-named-fns`,
    `<= 800`L/`46,080`B `file-budget` + `> 500`-line `S1` split radar, `doc-command-parity`, short
    `<id>#<slug>` `doc-ref:` citations + bidirectional `proof-symbol-parity`, `proptest >= 1.9` /
    `fast-check` / `Hypothesis` stateful trace & parser-totality suites (`prop-case-bound` +
    `test-prop-tail-band`), local + selective `workflow_dispatch` (`scope` + `base_ref`) diff-scoped
    `just check-mutants` (with agent trigger rules in `AGENTS.md` / skills), dictionary sort/dedup
    under `config-sorted`, renaming optional brownfield waiver support to TOML
    (`repo_lint_waivers.toml`), and retiring standalone `docs/plans/style_roadmap.md` ahead of
    composite UI package splitting.
- [x] **`Phase 2b-1` — 3-Crate `tools/repo_lint` `RepoVfs` Workspace, `proof-ref:`, `tools/tasks/`,
      & `S0 -> S2` Config Unification:**
  - Split `tools/repo_lint/` (`12 / 12` root stems) into a 3-crate sub-workspace sharing
    `tools/repo_lint/Cargo.lock` and `tools/repo_lint/target/` while building a single `repo_lint`
    binary: `repo_lint_core` (`Config`, in-memory/disk `RepoVfs`, `Diagnostic` + non-overlapping
    byte-span `TextEdit` `--fix` engine, `tarjan`, and pure AST/config analyzers free of Git CLI and
    `object`/`wasmparser`), `repo_lint_lsp`, and `repo_lint` (`[[bin]]` CLI + `contracts`,
    `symbols`, `thresholds`, `metrics`, `digest`).
  - Rename `doc-ref:` to `proof-ref:` (`proof-ref-anchor`) matching `docs/proofs/` and
    `proof-symbol-parity`, driven by declarative `[proofs]` (`dir`, `prefix`) in `repo_lint.toml`.
  - Extract workspace task runners (`clean.py`, `mutants.py`) from `tools/ci/` (`11 / 12` stems)
    into `tools/tasks/` (`[[targets]] id = "repo-tasks"`), and surface near-ceiling directory stems
    (`>= 10 / 12`) and `S0`/`S2` large modules (`> 600` lines) in `repo_lint digest` and
    `just metrics`.
  - Unify `S0 -> S2` configuration so `review-loop` reads `allowed_suppression_paths` and
    `AGENTS.md` byte budgets directly from `repo_lint.toml` via `tools.ci.decoders` (shrinking
    authorized `# pyright: ignore[reportAny]` files from `5` to `4`) and deduplicates JSON Schema
    builders in `review_loop/schema.py`.
- [x] **`Phase 2b-2` — Native CSS, Strict-HTML, & Custom TypeScript AST Rules in `repo_lint_core`
      (Retiring `stylelint*`, `html-validate`, & `tools/linters/`):**
  - Implement zero-dependency Rust CSS (tokenization, `!important` ban, duplicate property/selector
    checks, curated property allowlist, modern unit/color hygiene, Recess property-group ordering,
    and cross-rule `var(--*)` parity) and strict-HTML (`<!doctype html>`, void/tag balancing, unique
    `id`s, double-quoted `attr-sorted`, `kebab-case` `id`/`class`, `no-inline-script`,
    `require-main`, form label/button accessibility, `crossorigin` SRI, and `data-tab-target="#id"`
    parity) analyzers in `repo_lint_core`, removing `stylelint*` and `html-validate` (`-111` npm
    packages).
  - Port the 7 single-file `project/*` TypeScript AST rules (`class-encapsulation`,
    `declaration-spacing`, `identifier-case`, `no-inline-style-attribute`, `no-side-effect-assert`,
    `pure-api-contract`, `safe-url-sink`) onto `repo_lint_core`'s `oxc_ast` pass—deleting
    `tools/linters/`, `jsPlugins` serialization in `.oxlintrc.json`, and the 3-OS
    `check-tests-linters` CI job while keeping native `oxlint`/`tsgolint`, `knip`, `tombi`, and
    `cspell`—and replace `.agents/skills/custom-linter-rules` with `s0-verifiers-and-lsp` (updating
    `linters-agentic-meta` and `ci-build-tooling` specialist routing).
  - Unify `repo_lint_core` into a strictly acyclic 4-layer architecture (`rules/` shared `comments`,
    `ordering`, `stepdown`, `proofs`, `proof_symbols`, and `rust_cfg` engines below single-parse
    `lang/{css,html,markdown,python,rust,ts}` analyzers), halving Rust/TS AST parses across
    `check_vfs_raw` and `check_file` and giving Rust, TypeScript, and Python symmetric
    production-only outline boundaries with exact `ByteSpan` highlights.
- [x] **`Phase 2b-3` — Deterministic `repo_lint fix`, `repo_lint lsp`, & Zero-Dependency VS Code
      `.vsix` Extension:**
  - Wire deterministic `repo_lint fix` into `just fix` and LSP `textDocument/codeAction` Quick Fixes
    (`source.fixAll.repo-lint`) across Rust (`#[derive]`, `rust-attr-order`, `rust-mod-sorted`,
    `rust-item-spacing`), TypeScript (`declaration-spacing`), HTML (`attr-sorted`), CSS (Recess
    property ordering), and TOML/JSON/dictionaries (`config-sorted`), keeping semantic rules
    diagnostic-only.
  - Implement `repo_lint lsp` (`Content-Length` JSON-RPC 2.0 `stdio`, UTF-8 <-> UTF-16 position
    codec, open-buffer `RepoVfs` overlays, `publishDiagnostics`, clickable `proof-ref:`
    `DocumentLink`s, and optional `tools.py_repo_lint` diagnostics) paired with a zero-npm-dep VS
    Code client (`tools/vscode-repo-lint/`, launching the prebuilt `repo_lint` binary without Cargo
    lock contention and packaged into `.vsix` via Python `zipfile` in `tools/tasks/`).
- [x] **`Phase 2b-4` — Unified Native Python `S0` Analyzer & Single-Word `tarski` Framework
      Rename:**
  - [x] **`Phase 2b-4a` — Native `repo_lint_core::lang::python` unification:** Port
        `tools/py_repo_lint/`'s Python 3.15 AST outline (`py-public-first`, `py-constructor-first`,
        `py-call-stepdown`, `py-import-band`, `py-tail-main`), shared hygiene
        (`no-ambiguous-bool-params`, `no-nested-named-fns`, `prop-case-bound`,
        `test-prop-tail-band`, `comment-hygiene`, `no-suppression`), `stratum-isolation`, and
        `colocated-test` verifiers plus Stage-0 Python `digest` AST extraction natively into
        `repo_lint` using pure-Rust `ruff_python_parser` (`--domain=python`,
        `repo-lint/v0.3.0`)—deleting `tools/py_repo_lint/` and the LSP `.venv` Python subprocess
        bridge so `.py` buffers receive live `didChange` `ByteSpan` squiggles from one binary.
  - [x] **`Phase 2b-4b` — Pure `0`-behavior-delta `tarski` rename:** Rename the unified `S0`
        verification framework from `repo_lint` to **`tarski`** across `tools/tarski/` (`tarski`,
        `tarski_core`, `tarski_lsp`), `tarski.toml`, `tarski_waivers.toml`, `TARSKI_BIN`,
        `.github/actions/setup-tarski/`, `tools/vscode-tarski/` (`source.fixAll.tarski`, `tarski.*`
        settings), `tarski/v*` subproject release tags, `justfile`, `AGENTS.md`, `docs/**`, and
        `.agents/skills/**`.
- [ ] **`Phase 2b-5` — Composite `tsc -b` Multilayer UI & Unidirectional `AppStateSnapshot`
      Reconciliation:**
  - Route `"composite": true` and `"emitDeclarationOnly": true` `.d.ts` and `.tsbuildinfo` outputs
    cleanly to `target/` (resolving `TS6310` and `TS5096` under `allowImportingTsExtensions`),
    enforce strict `ESNext` (`src/core_protocol/`, target `core-protocol`), `DOM` (`src/core_dom/`,
    target `core-dom`), and `WebWorker` (`src/core_worker/`, target `core-worker`) `lib` isolation
    (keeping `OffscreenCanvas` transfer types out of pure `core-protocol`), build `src/server/` and
    `src/web/` from dedicated Vite roots, and evaluate Vite 8's built-in Oxc minifier
    `pure_funcs: ["assert"]` to retire `terser`.
  - Export Wasm FFI entrypoints with `#[unsafe(export_name = "strictCamelCase")]` typed in
    `*_api.ts` alongside deterministic `S0` `wire.rs -> protocol_api.ts` contract generation (also
    flipping `GENERATED_HEADER` in `tools/tarski/crates/tarski/src/contracts.rs` from
    `repo_lint emit-contracts` to `tarski emit-contracts` when regenerating `protocol_api.ts` and
    `frame_api.ts`) so ES2022 `#private` encapsulation and `ts-identifier-case` stay aligned,
    replace one-shot closure-owned `mount*Settings` state with a single idempotent
    **`AppStateSnapshot` + `sync(state)`** store ready for Undo/Redo, Reconnect, Presets, and `#...`
    share links, and sync `project.toml` (`[[review.specialists]]`, `rubric_test.py`) and
    `ui-architecture-and-ux/SKILL.md`.

---

## Phase 3 — `fractal_wasm` GitHub Pages App, Dirty-Tile + Frame-Ack Streaming, & Benchmarks

Ship `fractal_wasm` on GitHub Pages early—so every phase from Phase 4 onward lands on desktop and
web simultaneously—while keeping `fractal_server`'s WebSocket transport lean via atomic dirty-tile
bitmasks and client frame-ack back-pressure.

- [ ] **Shared-memory `fractal_wasm` & GitHub Pages PWA (`src/web/`):**
  - Compile `fractal_wasm` (`wasm32-unknown-unknown` via pinned `nightly-YYYY-MM-DD`
    `-Z build-std=std,panic_abort`) using per-invocation target feature flags and isolated target
    directories for **both** the threaded `+atomics,+bulk-memory,+mutable-globals,+simd128` `.wasm`
    and the cooperative time-sliced (`StepOutcome::Yield` every ~`8–12 ms`) single-worker non-atomic
    `.wasm` fallback (active on first-visit pre-SW loads, `Shift+Reload`, Firefox Private Browsing,
    and restricted WebViews, with a clear UI status note when `Threads` is locked to `1`).
  - Serve Safari-compatible cross-origin isolation headers (`same-origin` opener and `require-corp`
    isolation) in `fractal_server`, `vite.config.ts`, and a root-scope `./sw.js` compiled from
    `sw.ts` (`ServiceWorkerGlobalScope`, network pass-through, guarding
    `request.cache === "only-if-cached" && request.mode !== "same-origin"` for DevTools and
    `Shift+Reload` loops).
  - Drive the blocking `Coordinator Worker` (reusing `fractal_engine::render::RenderCoordinator` for
    identical work stealing and burst coalescing) via a shared-memory command ring and
    `Atomics.notify` (never starving JS `onmessage`), initialize raw Wasm worker `__stack_pointer`
    and `__wasm_init_tls` _before_ calling any Rust `extern "C"` entrypoint (using static `.js`
    worker assets for `worker-src 'self'` CSP and never calling `worker.terminate()`), refresh
    `Uint32Array(memory.buffer)` views after `memory.grow`, negotiate `WebAssembly.Memory`
    (`2 GiB -> 1 GiB -> 512 MiB -> 256 MiB`) paired with a **dynamic Wasm memory governor** (capping
    default backing-store pixels/DPR and dropping old buffers _before_ allocating replacements on
    `Resize` so `256 MiB` iOS Safari never OOM-aborts), wire `build-page-release` /
    `build-page-dev`, `run-page-release *args` (`alias page := run-page-release`), and
    `run-page-dev *args` (`alias page-dev := run-page-dev`) in `justfile`, and publish serialized
    GitHub Pages releases (handling initial zero-tag deployments).
- [ ] **Shared binary frame golden vector + `64x64` dirty-tile bitmask & frame-ack streaming
      (`fractal_server` <-> `src/server/`):**
  - Commit a shared deterministic binary frame fixture verified by `server/frame_encoder.rs` and
    `frame_decoder.ts` in `just check`, and embed `(acknowledged_seq, pass_index, viewport_pose)` in
    the frame header to anchor Phase 4 reprojection.
  - Stream **only modified `64x64` pixel tiles** tracked by `SafeImage`'s `1 KiB` atomic dirty
    bitmask (**skipping RLE and per-connection `prev_pixels` shadow-buffer bloat**), replace blind
    `33 ms` polling with **client `rAF` frame-ack back-pressure** (`<= 1–2` frames in flight,
    scaling up to 120 Hz on fast coarse passes while auto-throttling 4K/8K transfers cleanly), and
    union dirty rectangles across `rAF` ticks before `putImageData`.
- [ ] **Zero-dependency Rust release benchmark (`examples/bench_render.rs`), automated symbol
      checks, & dual-host skill sync:**
  - Time canonical exterior, boundary, and interior scenes with `std::time::Instant` outside
    `just check` to track `ms`, `Mpx/s`, `ns/iter`, and dirty-tile encode throughput, extending
    automated unstripped release-symbol checks (`CARGO_PROFILE_RELEASE_STRIP=none`) across baseline
    non-FMA `x86_64` and unstripped `wasm32-unknown-unknown` `.wasm` function symbols to confirm
    zero software `libm::fma` linkage.
  - Update `wire-protocol-and-fractals/SKILL.md` and `.agents/review_overlay.md` so every new
    fractal or setting wires across **both** `fractal_server` (dirty-tile/frame-ack WS) and
    `fractal_wasm` (shared-memory command ring, `__stack_pointer` / `__wasm_init_tls` init order,
    zero `worker.terminate()`, `StepOutcome::Yield`, and `256 MiB` memory governing).

---

## Phase 4 — 120–240 Hz Gesture Reprojection, Rich Navigation, HUD/Status Bars, & Cost Stealing

Deliver rubber-band-free 120–240 Hz gesture reprojection, multi-touch/keyboard/rotation controls, a
Preset Gallery, scalable top/bottom HUD chrome, AA accessibility, and `u64` cost-aware work stealing
across desktop and web.

- [ ] **Idempotent reconnect & visibility-gated multi-tab handoff:** Reconcile repeat `ServerInit`
      via `AppStateSnapshot` without DOM duplication, gate auto-reconnect on tab visibility/focus to
      prevent two-tab eviction loops, and show a subtle disconnected badge on `src/server/`.
- [ ] **120–240 Hz `ack_seq`-anchored transient reprojection & rich canvas navigation:**
  - Wrap canvases in a permanent `<div id="viewport-stage">` owning all pointer/wheel/touch
    listeners (preserving scaled bitmaps across window resize instead of flashing black, and
    enabling seamless 2D <-> WebGPU `<canvas>` swapping in Phase 10).
  - Double-buffer committed frames in the Worker and apply only the **unacknowledged gesture
    residual** $T_{\text{current}} \circ T_{\text{ack}}^{-1}$ from the frame header's
    `(acknowledged_seq, pass_index, viewport_pose)`, compositing coarse `1/4096` blocks _under_
    sharp `1x` reprojection bitmaps during active drags to eliminate rubber-banding and
    resolution-shock flicker.
  - Coalesce pointer/wheel/slider inputs per `rAF`, separate touchpad-pinch (`ctrlKey` wheel) vs.
    mouse-wheel sensitivity, and add two-finger pinch+pan+rotate, keyboard pan/zoom (`Arrows`,
    `+`/`-`, single-pointer non-drag alternatives, and `range` slider focus scoping), double-click
    zoom, `Shift+Drag` marquee zoom, an isolated-preview **Mandelbrot-to-Julia picker** (supporting
    tap/reticle selection on touchscreens plus string coordinate inputs), a curated **Preset
    Gallery** and `?` shortcut cheat-sheet, and **viewport rotation ($\theta$)**—keeping $\theta =
    0$ on the row-hoisted `cy` fast path and evaluating $\theta \neq 0$ from global pixel origins
    via CPU `(cos_theta, sin_theta)` and plain `*`/`+` for tile-split bit-exactness without software
    `libm::fma`.
- [ ] **Scalable top HUD bar, bottom status bar, `Ctrl+Z` Undo/Redo, & AA accessibility / mobile
      polish:**
  - Split chrome into a compact **top-left HUD action bar** (`Settings`, `Presets`, `Undo`/`Redo` on
    coalesced settle checkpoints—decoupled from browser `history.pushState`—`Reset`, `Julia Pick`,
    `Nucleus Find`, `Share`, `Save`, collapsing secondary actions into `"More"` on narrow screens)
    and a **bottom status bar** (phase-aware progress/ETA, shared non-modal toast feedback, and
    optional collapsible coordinate/magnification readout), respecting `100dvh` and
    `env(safe-area-inset-*)`.
  - Implement full WAI-ARIA `tablist`/`tab`/`tabpanel` roving `tabindex`, `aria-expanded` and
    `Escape` focus return, `<fieldset>` group labels, `aria-pressed` swatches, milestone-only
    `aria-live` announcements, `--z-*` stacking-context tokens (`isolation: isolate`),
    `prefers-reduced-motion` and photosensitive flash-rate caps on overlays/palette cycling,
    `prefers-reduced-transparency` and `forced-colors: active` opaque/bordered panel fallbacks,
    `>= 4.5:1` default panel contrast (`>= 75%` default opacity with a safe floor and adaptive
    borders), scroll-isolated `.tab-content` (removing `resize: both` inline style lock-in),
    `>= 24–44px` coarse-pointer hit targets, and a ~45%-height mobile peek-sheet that leaves the
    fractal visible while adjusting controls.
- [ ] **Palette ergonomics, `1x` interior mask reuse, & `u64` summed-area cost-aware work
      stealing:**
  - Add gradient-bar stop selection/reordering and cyclic phase offset/animation, reuse `1x`
    interior masks to skip interior allocation/traversal on `4x`–`4096x`, and guide `Renderer` work
    stealing and ETA with a **`u64` summed-area table** (`128 x 64 = 64 KiB`, immune to `u32`
    overflow past `262k` iterations) tracking actual executed loop steps (excluding 0-step
    cardioid/bulb shortcuts) plus parent-to-child exponentially weighted moving-average rate
    inheritance.

---

## Phase 5 — `16 B/px` Quantized `1x` Cache, `FloatExp` Smooth/DE/3D Shading, `Oklab`, & 12-Bit LUTs

Enable instant 60–120 FPS client-side `1x` re-shading and global histogram mapping while eliminating
high-iteration float quantization, derivative overflow, `0/0` normal spikes, muddy gradient
midpoints, and 1-LSB LUT drift.

- [ ] **Memory-governed `16 B/px` `1x` cache, inter-pass CDF barrier, & Worker-local 60–120 FPS
      re-shading:**
  - Pack `(iter: u32, frac: u16, normal_angle: i16, log_de: f32, flags_basin: u32)` into
    **`16 B/px`** (`128` bits via tear-free SoA atomic planes / generation tags and
    `Vec::try_reserve` governed by Wasm memory headroom) so smooth coloring preserves fractional
    precision past `1,000,000+` iterations without blowing mobile heaps.
  - Enforce a `Renderer` barrier after `1x` when global histogram CDF is active (forcing `1x` if
    unchecked and excluding trapped interior pixels), rotate cached normals by $-\theta$, transfer
    `1x` shading planes to the Worker once `1x` completes so 2D circular light-pad, keyboard/numeric
    angle controls, and palette sliders re-shade locally at 60–120 FPS without `2 GB/s` WebSocket
    pixel floods, **skip directly to `4x`–`4096x` AA refinement** on drag release without
    recomputing `1/4096`..`1x` orbits, and fold `Overlay` toggles into `General`/`Render` so
    `Shading` fits cleanly as the 5th tab within `310px`.
- [ ] **Mode-specialized smooth escape, `FloatExp` derivatives, `Oklab` gamut clamping, & 12-bit
      round-trip-exact LUTs:**
  - Keep plain integer kernels register-pure while raising smooth/3D `bailout_sq`
    ($\text{bailout\_sq}^d < \text{f64::MAX}$ with `!(norm_sq < bailout_sq)` `NaN`-safe exit),
    normalizing leading coefficients by **$d - 1$** ($\ln R + \frac{\ln |a_d|}{d - 1} > 0$),
    applying `rem_euclid` cyclic wrapping, and guarding two-step convergent smoothing against
    $\delta_{n-1} \ge 1$ pre-image-bulb `NaN` rings and $\delta_n == 0$ mantissa underflow.
  - Guard disconnected Julia $z'_n == 0$ (`0/0`) in DE and 3D normals, scale running derivatives via
    `FloatExp` so $|z'_n|^2$ never overflows at $10^{-12}..10^{-305}+$, clamp `Oklab -> linear sRGB`
    channels to `0.0..=1.0` before gamma encoding (matching CSS `linear-gradient(in oklab ...)` in
    `settings/color.ts`), and average sub-samples via half-bit rounded 12-bit (`4 KB` L1-resident)
    round-trip-exact `sRGB <-> linear` LUTs
    (`forall s: lin12_to_srgb8[srgb8_to_lin12[s]] == s`)—syncing `ui-architecture-and-ux/SKILL.md`
    and `.agents/review_overlay.md` with `#viewport-stage`, top HUD / bottom status chrome, the
    5-tab `Shading` layout, and Worker-local `1x` re-shading.

---

## Phase 6 — Crash-Safe Persistence, On-Demand Share Links, & Streamed RGB Save-Only Mode

Persist sessions and user creations safely, share lossless PNGs and exact GitHub Pages links across
platforms, and stream multi-gigapixel exports without RAM blowups or premature server shutdowns.

- [ ] **Crash-safe persistence, `fractal_state::schema`, & isolated user files:**
  - Add `crates/fractal_state/src/schema.rs` (`pub mod schema`, `SCHEMA_VERSION`, `StateSnapshot`
    covering viewport pose + render/palette state, `encode_state_json`, `decode_state_json`) and
    persist versioned (`schemaVersion`) JSON state with string/hex-ready coordinate fields, storing
    volatile `session.json` separately from user `bookmarks.json` and `palettes.json` in OS user
    directories (`%APPDATA%`, `$XDG_CONFIG_HOME` / `$XDG_DATA_HOME`,
    `~/Library/Application Support`) via debounced temp-write + `sync_all` + Windows-AV-retry
    `rename`, a **startup-only** dirty-boot sentinel (armed only across boot restore and initial
    coarse pass so `Ctrl+C` never wipes sessions), `--reset-session`, and namespaced
    `IndexedDB`/`localStorage` (`fractal-explorer:v1:*`, also boot-sentinel guarded) plus JSON
    export/import on web (`#...` URL hash takes precedence on fresh tab open).
- [ ] **Chunk-filtered PNG metadata, on-demand `#...` share URLs, & inflation/resource bounds:**
  - Walk PNG `(len, type)` chunk headers on the client to extract **only** the `<= 64 KiB` fractal
    metadata chunk (skipping multi-MB `iCCP`/`eXIf` pre-image-data chunks), generate canonical
    GitHub Pages `#...` share links **on demand** in a `Share` dialog using compact **hex/base64url
    binary mantissa + exponent** (`O(L)` exact `0-ULP` round-trip without `history.replaceState`
    rate-limit errors, prompting embedded-PNG sharing above ~`2 KB`), and enforce strict
    post-decompression (`<= 64 KiB`), string-length, exponent, and degree bounds in `fractal_state`
    (backed by hostile-input fuzz corpora in `just check-deep`).
- [ ] **Direct-to-disk server PNG exports & decoupled Save-Only Mode:**
  - Keep `fractal_engine` producing pure raw RGB pixel strips (`3 B/px`), using the small
    `#![forbid(unsafe_code)]` pure-Rust `png` crate in native host crates (`fractal_server` and
    Phase 10 CLI `fractal_gpu`, verified by exact Rust PNG round-trip decode tests in `just check`)
    and native browser `CompressionStream("deflate")` / `OffscreenCanvas.convertToBlob` on
    `fractal_wasm`.
  - On `fractal_server`, stream Save-Only exports **directly to disk** inside a dedicated export
    directory (`--output-dir` CLI override, accepting only sanitized `[A-Za-z0-9_-]` filename stems
    over WebSocket via `.png.part` + `sync_all` + atomic rename and incrementing the server's
    active-job idle-exit refcount so exports finish cleanly even if the browser closes, streaming
    lightweight progress + downsampled preview strips while connected); on `fractal_wasm`, open
    `showSaveFilePicker` synchronously inside the click gesture on Chromium with RAM-capped `Blob`
    fallback warnings on Safari/Firefox.
  - Run a fast `1x` histogram pre-pass (or reuse viewport CDF) when Global Histogram CDF is active,
    evaluate each `>= 256`-row strip's bottom seam row independently for
    `FloodFill`/`MarianiSilver`, and drive web export progress via Worker timers (acquiring optional
    foreground screen wake lock on Main Thread only while visible).

---

## Phase 7 — Expanded Built-In Fractals, `FloatExp` $2\times 2$ Real Jacobians, & Smith Division

Expand register-resident native kernels across non-holomorphic folding and convergent root-finding
families ahead of deep-zoom perturbation and the general formula compiler.

- [ ] **Escape-time & non-holomorphic folding kernels:** Add **Burning Ship** (using the upright
      conjugated recurrence `(|Re(z)| - i|Im(z)|)^2 + c` so it renders mast-up with bow on the left
      at $\theta = 0$ under upward `+Im(c)`, while Phase 9 supports either sign), **Tricorn /
      Mandelbar**, **Celtic**, and integer-power **Multibrot**—forcing `Scanline`
      (`effectiveStrategy`) across **Burning Ship, Tricorn, Celtic, and Newton** alike, and
      propagating a **shared-exponent `FloatExpJacobian` (`[f64; 4] + i32`)** for $2\times 2$ real
      cotangent pullback $J_n^T z_n / |z_n|^2$ with rank-1 fold-pre-image zero-norm ($\|J_n^T
      z_n\| == 0$) guards so non-holomorphic DE and 3D normals never overflow past `10^-150` or
      produce `0/0 = NaN` spikes.
- [ ] **Overflow/zero-safe convergent Newton kernels:** Add built-in **Newton fractals** (`z^3 - 1`,
      `z^4 - 1`, canonical polynomials) using Smith scaled complex division with immediate
      zero-denominator/`NaN` bailout (guarding critical points such as $z_0 = 0$) and pre-image-safe
      two-step smooth plus deterministic canonical root-basin shading—updating `AGENTS.md` to permit
      guarded division in rational kernels.

---

## Phase 8 — `fractal_math`, Pinned-Window BLA, Dual-Orbit Julia Rebasing, & Deep Zoom

Extract a dedicated zero-dependency `fractal_math` crate and break past the `f64` precision floor
(~`10^-15`) using Bilinear Approximation (BLA), critical-point dynamic rebasing, and memory-bounded
checkpoint orbit windows.

- [ ] **Dedicated `fractal_math` crate (`[profile.dev.package.fractal_math] opt-level = 2`):**
      Pure-Rust limb-array `BigFloat` (truncated schoolbook + Karatsuba with `deg_c`-scaled and
      `>= 2` truncation guard limbs, **50-line fixed-guard-digit decimal conversion** for text
      inputs, and exact hex/base64url mantissa serialization, covering past `10^-3,000`) plus
      `FloatExp` / `FloatExpComplex` (upgrading `CartesianSpace::scale_inv` and `Julia.c` past
      $10^{-324}$ while keeping `just check` `< 2.0 s`).
- [ ] **Pinned Window `0` + checkpoint `ReferenceOrbit`s, close-approach side-table, & nucleus
      finding:**
  - Store `262,144`-step `(f64, f64)` orbit windows (`4 MiB`) **paired with a sparse
    `Vec<(u32, FloatExpComplex)>` side-table** for close approaches ($|X_n| < 10^{-300}$ or $|Y_n| <
    10^{-300}$ so $Z_n$ never flushes to `0.0` at `10^-500+`).
  - **Permanently pin Window `0` and its local BLA skip tree (`~14 MiB`)** alongside `BigFloat`
    orbit checkpoints every `262,144` iterations (`~200 KiB`) and multi-wavefront worker sample
    buckets (`4,096–16,384` samples/worker), reuse valid orbits across `Pan`/`Zoom`/`Rotate`, poll
    `interrupt_flag` every ~`4,096` steps in **both** `ReferenceOrbit` and per-pixel perturbation
    loops (`< 16 ms` cancellation), and support holomorphic Newton-Raphson plus backtracking
    line-search $2\times 2$ real-Jacobian nucleus finding (crease-safe on real-axis $c_y = 0$
    Burning Ships).
- [ ] **Direct Bilinear Approximation (BLA) & Mandelbrot / Dual-Orbit Julia / Burning Ship
      rebasing:**
  - Build **BLA** ($O(M)$ linear skip tables valid at $n = 0$ and after every rebase, rebuilding
    merged validity radii when $|\Delta c|_{\max}$ grows on zoom-out/pan, and clamping Burning Ship
    1-step BLA radii to axis clearance $\min(2\varepsilon |Z_n|, |X_n|, |Y_n|)$).
  - Use **single-reference critical-point dynamic rebasing** ($|Z_m + \delta| < |\delta| \implies m
    \leftarrow 0$) on Mandelbrot and component-wise axis-fold checks on Burning Ship, **precompute a
    second Critical-Point Reference Orbit on Julia sets** ($Z^{\text{crit}}_0 = 0$, since
    $Z^{\text{view}}_0 = z_{\text{center}} \neq 0$), reserve secondary Pauldelbrot glitch orbits
    strictly for unresolved/multi-critical cases (forcing `Scanline` whenever multi-reference passes
    run), enforce bidirectional `FloatExp <-> f64` promotion/demotion around `10^-140` without
    per-pixel delta `CycleDetector` false positives, and verify with pre-periodic and sub-`10^-308`
    close-approach `BigFloat` oracles in `just check` (sparse probes) and `just check-deep`
    (`128x128` grids)—capturing deep-zoom/BLA/rebasing invariants in a dedicated progressive
    `.agents/skills/deep-zoom-perturbation/SKILL.md` skill (registered under
    `[project].portable_exempt_paths` in `project.toml`) and `.agents/review_overlay.md` so
    `AGENTS.md` stays `< 15,000` bytes.

---

## Phase 9 — `fractal_formula`, $O(M)$ Forward-Mode AD, Soundness Analysis, & CPU Bytecode VM

Add a dedicated `fractal_formula` crate compiling user equations via $O(M)$ Forward-Mode Automatic
Differentiation to a register/SIMD CPU Bytecode VM (keeping 100% of GPU shader emission deferred to
Phase 10), paired with a wide Formula Drawer.

- [ ] **Depth- & degree-bounded Pratt parser + $O(M)$ Forward-Mode AD over CSE/SSA DAG IR:**
  - Parse formulas with strict AST recursion, node, **and propagated total polynomial degree
    (`<= 32`) caps** (blocking composed `((((z^8)^8)^8)^8)` degree blowups), lowering Forward-Mode
    Dual, holomorphic 3-Jet, or **$2\times 2$ real-Jacobian matrix Newton** (when
    `conj`/`re`/`im`/`abs` appear, guarding `abs(0)` `0/0`) over a CSE/SSA DAG IR in strictly $O(M)$
    ops.
  - Pair with canonically quantized/sorted deterministic root-basin coloring, `.to_bits()`
    signed-zero cycle checks across branch cuts, and typing-debounced diagnostics plus capability
    badges (`effectiveStrategy`, `perturbationSupported`) inside a **collapsible Formula Editor
    drawer (`min(520px, 100vw - 20px)`)**.
- [ ] **Polynomial interior-skipping preconditions & multi-critical perturbation:**
  - Enable `FloodFill`/`MarianiSilver` only when static analysis proves: (1) $F(z, c)$ lowers to a
    bivariate polynomial with `deg_z >= 2`, bounded `deg_c`, and dynamic escape radius
    $R > |a_d|^{-1/(d-1)}$, (2) $z_0$ and $c$ are holomorphic polynomials in the **same** complex
    screen variable $\zeta$, (3) `NaN`-safe `!(norm_sq < bailout_sq)` infinity bailout, and (4)
    uniform interior shading under single-pass evaluation; otherwise fall back to `Scanline`.
  - Lower degree-bounded binomial delta recurrences, BLA, and simultaneous root-found critical-point
    ($\partial F / \partial z = 0$) secondary reference orbits for polynomial ASTs.
- [ ] **CPU Register/SIMD Bytecode VM:**
  - Emit a `Copy`, zero-allocation register/super-instruction and lane-compacted SIMD `BytecodeVM`
    (sharing identical binary-power lowering and hardware-FMA gating between `eval_ast` and
    `BytecodeVM` for `0-ULP` scalar parity, with `4,096`-step interrupt polling and narrow
    `#[expect(clippy::cognitive_complexity)]` strictly on the hot dispatch loop)—documenting parser,
    AD, soundness, and VM parity rules in `.agents/skills/formula-and-gpu/SKILL.md` (registered
    under `[project].portable_exempt_paths` in `project.toml`) and `.agents/review_overlay.md`.

---

## Phase 10 — Co-Located Browser WebGPU, `fractal_formula` Shader Code Generation, & Opt-In `fractal_gpu`

Consolidate 100% of GPU work at the end—accelerating built-in fractals, deep-zoom perturbation, `1x`
re-shading, and `fractal_formula` SSA DAGs via browser WebGPU without WebSocket VRAM round-trips,
`128 MiB` overflows, or TDR driver resets.

- [ ] **Co-located uniform browser WebGPU, native desktop `BigFloat` orbit assist, & safe canvas
      switching:**
  - Run interactive GPU pixel rendering **100% uniformly in browser WebGPU** across both `src/web/`
    and `src/server/` (eliminating `48`-bit `df64` vs. `53`-bit `f64` seams and PCIe/WebSocket
    read-backs; on `src/server/`, `fractal_server` computes fast native 64-bit `BigFloat`
    `ReferenceOrbit` and BLA windows and streams those compact `~4 MiB` tables to browser WebGPU),
    while placing opt-in native `wgpu` in `[workspace] exclude` `fractal_gpu` strictly for headless
    CLI, multi-gigapixel exports, and `just check-deep` shader parity CI tests.
  - Present via a persistent 8-bit RGBA `GPUTexture` and UV-reprojection blit shader (sharing Phase
    4's `ack_seq` `3x3` affine matrix for 120–240 Hz gestures and 32-bit integer **2D storage
    textures** for 120 FPS `1x` re-shading, exempt from `128 MiB` storage-buffer caps), swapping
    dedicated 2D / WebGPU `<canvas>` elements inside `<div id="viewport-stage">` for seamless GPU
    toggling and `device.lost` CPU fallback.
- [ ] **Spatial `512x512` + `< 16 ms` TDR-paced slicing, uniform-XOR Veltkamp `df64`, `FloatExp32`
      deltas, & shader emitter:**
  - Outer-slice **spatially (`<= 512 x 512` x `1..4` sub-samples = `16–64 MiB` constant VRAM,
    strictly `< 128 MiB` `maxStorageBufferBindingSize` even at 8K)** and inner-slice `< 16 ms`
    bounded `for (var i: u32 = 0u; ...)` iteration windows paced to `<= 2` in-flight submissions via
    `queue.onSubmittedWorkDone()`, validating `(render_id, generation)`.
  - Implement WebGPU `df64` via Veltkamp bit-cast splitting with **runtime uniform-zero XOR
    barriers** (so Tint/Naga/DXC `InstCombine` cannot fold splits back to `f32`), promote
    **perturbation deltas $\delta_n$, small $Z_n$, BLA coefficients, and derivatives** to
    `FloatExp32` / `FloatExpDf64` past `~10^-30` (overcoming `f32`'s `10^-38` exponent floor), and
    add the **`SSA DAG` WebGPU compute-shader emitter** (`let t_k = ...;` bindings, sanitized
    `t0..tN` identifiers) to `fractal_formula`—validating all static and emitted shaders on CPU
    inside `fractal_gpu` (`just check-deep`, zero extra crates in the default `Cargo.lock`) via
    `naga`'s front-end parser and validator (no GPU required, plus recommending the WebGPU shader
    language-server extension in `.vscode/extensions.json`) and extending
    `.agents/skills/formula-and-gpu/SKILL.md`, `project.toml` (`[[review.specialists]]`
    `fractal_gpu/` and shader routing), and `.agents/review_overlay.md` with `< 128 MiB` slicing,
    TDR pacing, and `df64` barrier invariants.
