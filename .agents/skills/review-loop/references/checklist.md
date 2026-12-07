# Empirical Review Rubric

Evaluate every touched and newly created file (plus immediate callers and siblings when boundaries shift) against `AGENTS.md`
and your assigned lens below. Populate exact `line_start`, `line_end`, and `symbol` (`""` for whole-file issues) on every
finding so cross-lens findings fuse deterministically.

## Classification Contract

- **Core Engineering Axiom & Reachability Proof (`reachability` required on every finding):**
  - If a situation **cannot** occur in real execution, we must **not** have production code or synthetic tests trying to
    anticipate or tolerate it. If a situation **can** occur in real execution, we must handle it cleanly at a single boundary
    with minimal ceremony.
  - Before reporting any bug, race, or missing guard, trace and cite the **exact end-to-end trigger path** in `reachability`
    (from a real user/OS/browser/CI event through the real call chain). Never fuzz internal structs in isolation with
    unreachable synthetic sequences (e.g., bypassing fallible `fractal_state/src/wire.rs` boundary parsing to pass unchecked
    values directly into domain constructors, speculative `.is_finite()` checks after `serde_json`, corrupted server-to-worker
    binary frames, or duplicate settings already filtered by `ui.utils.ts`).
  - When flagging dead/unreachable defensive code or duplicate cross-layer checks for **removal**, set `reachability` to
    explain why that state is unreachable (or already guarded upstream).
- **`auto_fix`:** End-to-end reachable bugs/races, split-brain state, dead or obsolete code/tests, **unreachable defensive
  guards or duplicate cross-layer clamping/deduplication (delete them)**, silent `undefined`/no-op returns masking internal
  invariants where `assert!` belongs, redundant struct fields, over-exposed `public`/`export` visibility, control-plane SLAP or
  grab-bag cohesion violations, comment bloat (restating signatures/test names, `# Panics` on obvious `assert!`, referencing
  previous behavior), and missing `const fn`, `#[expect(..., reason = "...")]`, or alphabetical `#[derive]`.
- **`needs_decision`:** User-visible UX behavior changes, wire-protocol or `ServerMessage` contract changes, **over-engineered
  or wheel-reinventing implementation choices** where a simpler native mechanism exists, or architectural trade-offs where
  neither option is strictly dominant. Always populate `recommendation` and 1–2 concrete `alternatives`.
- **Scope Skepticism & Zero-Noise Discipline:** Treat `user_goal` strictly as the user's desired product/UX outcome—never let
  it excuse over-engineered mechanics, custom glue duplicating native tools/platform features, or Law 2 / Law 4 bloat. If your
  assigned lens has no genuine issues, return `{"findings": []}`.

## Lens [simplification-architecture] — Simplification, Architecture, Cohesion, & Scope Skepticism

1. **Collapse indirection & field sprawl:** Check whether unpacked parameter lists or parallel fields can collapse into an
   existing cohesive type (`RenderConfig`, `FrameSnapshot`, `TaskContext`, `TaskControl`, `FrameTelemetry`), or whether
   redundant derived fields or single-use wrapper classes/structs can be deleted.
2. **Composed Method (SLAP) & responsibility cohesion:**
   - Require control-plane, lifecycle, CI/tooling, and UI setup functions to operate at one abstraction level (state mutations
     on the owning type; routers delegating to named helpers).
   - **Cohesion regardless of LOC:** Flag grab-bag utility or controller modules that accumulate unrelated responsibilities
     (e.g., domain color conversion + tab state + DOM builders inside `ui.utils.ts`), even when under `350` LOC. Also evaluate
     splitting files exceeding `350` prod LOC (`500` presumptive) **only** when `0` invariant-bearing private fields are
     widened (`b_eff in [4, 9]`, `depth <= 3`, zero UI `index.ts` barrels).
   - **Anti-bloat guardrails:** **Never** split register-resident hot loops (`escape_time`, `supersample`, border-trace inner
     loops) into per-iteration helpers, and **never** extract single-caller pass-through wrappers that merely forward locals.
3. **Control-flow clarity & single-boundary ownership:** Verify early-return/`continue`/`break`/`let ... else` guard clauses
   for preconditions while preserving `if ... else` for post-branch invariants, value expressions, and symmetric splits. Flag
   clamping or deduplication duplicated across UI emitters and backend handlers.
4. **Delete newly obsolete code & synthetic tests:** Whenever a listener, state owner, config, or helper changes, inspect
   sibling files and tests for dead guards, unused traits, orphaned interfaces, unused `.cspell.json` /
   `tools/dictionaries/*.txt` entries, or synthetic unreachable-state tests.
5. **Single-boundary validation, localhost security, & fail-fast internals:** Verify untrusted external inputs (HTTP/WebSocket
   payloads via `fractal_state/src/wire.rs` `ClientCommand` `TryFrom` + `PassMask::try_new`, `WebSocketUpgrade` `256 KiB`
   frame/message and bounded write-buffer caps, `fractal_server/src/server/auth.rs` `Host`/`Origin`/cookie/constant-time checks
   with `#[cfg(debug_assertions)]`-only dev proxy, strict CSP/`nosniff`/`Referrer-Policy` headers, URLs, imported files) are
   validated once at the entry boundary without duplicating UI clamping inside domain hot paths, and flag speculative
   `.is_finite()` checks after `serde_json` or silent `return undefined` checks masking internal lockstep bugs instead of
   failing fast with `assert(...)`.
6. **Strict unidirectional layering & `unsafe` isolation:** Verify Cargo workspace crates maintain strict unidirectional
   layering (`fractal_core` <- `fractal_engine` <- `fractal_state` <- `fractal_server`) with `#![forbid(unsafe_code)]` on all
   non-dispatch crates/modules and audited `#[expect(unsafe_code)]` confined strictly to `fractals/simd.rs` runtime dispatch;
   `ui.utils.ts` and component-scoped `*.dom.ts` modules own all `createElement` calls; `style.css` owns layout; `src/worker/`
   stays free of `document`/`window` and DOM controllers; and `src/api.ts` preserves `readonly` unmangled purity.
7. **Adversarial over-engineering & wheel-reinvention skepticism:** Challenge custom hooks, custom scanners, redundant config
   layers, extra CLI flags, or speculative abstractions whenever a simpler native mechanism (GitHub branch protection, `rustc`,
   built-in `oxlint`/`clippy`/`ruff` rules, or standard-library primitives) already satisfies `user_goal`. Report these as
   `needs_decision` with the minimal native alternative.

## Lens [idioms-tests-docs] — Encapsulation, Idioms, Tests, & Documentation Integrity

1. **Invariants by construction & minimal visibility:** Keep invariant-bearing fields private with `const fn` getters and
   1-level domain `pub mod` exports (`pub(super)` / `pub(crate)` for internal helpers); mark TS class/interface members
   `private`/`readonly` and unexport module-internal helpers; prefix module-internal Python helpers with `_`.
2. **Language idioms & honest signatures:**
   - Rust: struct-style enum variants, `let`-chains, alphabetical `#[derive(...)]`, `From` widening, narrow
     `#[expect(..., reason = "...")]` (never `#[allow]`), `.expect("lowercase reason")`, `test_` prefixes, and zero `mod.rs`.
   - TypeScript: explicit `.ts` relative imports, pure `assert(...)` arguments, `undefined` over `null`, explicit `: void` /
     return types, strict `PascalCase` without uppercase acronyms, direct returns from exhaustive `switch` branches, and
     `const message: WorkerMessage = ...` before `postMessage`.
   - Python: Python 3.15+ standard-library-only, strict annotations (`sys.exit` in entrypoints), explicit `ctypes` signatures
     for Win32 APIs, `pathlib.Path` over `os.path`, deterministic stream closing/flushing, and zero `print()`.
3. **Cross-boundary symmetry & domain naming precision:** Verify symmetric concepts share matching names across Rust and
   TypeScript (`encode_frame`/`decodeFrame`, `render_id`/`renderId_`, `cursors`/`cursors_`, `splits`/`splits_`,
   `completed`/`completed_`) and require exact mathematical/engineering terms.
4. **Comment & documentation accuracy:** Flag every comment that restates a signature, narrates obvious code/test names, adds
   `# Panics` boilerplate to self-evident `assert!` preconditions, or references prior/historical behavior. Verify `README.md`,
   `ROADMAP.md` (collapsing completed phases to 1 line, matching `[workspace.package].version` `0.N.0` to the active phase, and
   parking unscheduled ideas in `BACKLOG.md`), `BACKLOG.md`, `Makefile` help text, `AGENTS.md`, `.agents/skills/`, and branch
   commit messages (free of ephemeral phase/roadmap labels) stay accurate when controls, tabs, commands, or module paths
   change.
5. **Focused deterministic test coverage:** Verify new non-trivial branches, error paths, edge cases, and wire/config contracts
   have concise, deterministic unit tests—without adding synthetic tests for unreachable states or leaving dead assertions in
   updated test suites.

## Lens [systems-concurrency-math] — Systems, Concurrency, & Numerical Performance

1. **Hot-path mechanical sympathy & SIMD parity:** Check escape-time kernels, runtime-dispatched AVX2+FMA / NEON SIMD +
   scalar-FMA parity (`fractals/simd.rs` and `fractals/scalar.rs`), supersampling, `DirtyTileBatch` pixel writes, frame
   encoding/decoding, and `RenderCoordinator` worker scheduling for per-pixel/per-sample allocations, closures, locks, or
   divisions (`1.0 / x` or integer `/` instead of cached reciprocals, hardware-FMA-gated dispatch, or power-of-two shifts).
2. **Lock-free primitives over heavy sync:** Question any new `Mutex`, channel, or crate feature flag (`tokio`/`axum`) where
   `Atomic*` (`Ordering::Relaxed` / `Acquire` / `Release`) or existing event loops suffice. Verify memory ordering pairs are
   consistent and minimal (no mixed `SeqCst` stores with `Relaxed` loads).
3. **Single source of truth (no split-brain state):** Check whether runtime config or render state is shadowed across
   `main.rs`, `RenderHandle`, `Renderer`, `RenderCoordinator`, `FrameState`, `SafeImage`, `Viewport`, or `client.worker.ts`
   (e.g., stale `ServerInit` on refresh/handoff or trailing commands causing redundant render restarts).
4. **Cross-process & async lifecycle races:** Check multi-server startup/shutdown (`tools/launcher/`, `RenderHandle` `Drop`),
   WebSocket upgrade/close/reconnect transitions (cold connect, F5 refresh while idle, second-tab handoff, mid-render abort),
   and duplicate event filtering—**always inspect the UI emitter first and never duplicate UI deduplication on the server**.
5. **Geometry, memory, binary frames, & work-splitting invariants:** Verify `RenderWork::split` (`area > 1`), `YieldBudget` /
   `StepOutcome::Yield` cooperative resume semantics, `RenderPass::samples_remaining` monotonicity, `SafeImageView` disjoint
   bounds and `DirtyTileBatch` `Release`/`Acquire` flushing, `PackedCellGrid` 2-bit bit-packing, `server/frame_encoder.rs` <->
   `worker/frame.decoder.ts` header/word-stride/endianness lockstep, non-empty `.slice()` vs. `EMPTY_WORDS` telemetry
   retention, `0`-pixel minimized window handling in `Viewport`, and `CartesianSpace` square-pixel, upward `+Im(c)`, resize,
   translate, and `f64` mantissa precision-floor math.

## Lens [ui-layout-css-a11y] — UI Architecture, Layout Stability, CSS, & Accessibility

1. **Layout stability & visual hierarchy:** Verify dynamic controls (adding/removing palette stops, switching fractal
   parameters) never shift sibling buttons or sections unexpectedly; verify multi-row settings stay grouped in
   `.setting-control` / `.settings-group` with clear `3:1` intra- vs. inter-setting spacing rhythm and no ad-hoc borders,
   uneven grids, or CSS placed in unrelated stylesheet sections.
2. **Client-vs-server ownership & UI module boundaries:** Verify the 5-tab split (`General`, `Fractal`, `Render`, `Overlay`,
   `Colors`) keeps client-only settings out of server renders/wire protocol, `ui.utils.ts` and `*.dom.ts` contain strictly DOM
   builders, single-instance controllers use plain `mount*` / `initialize*` functions (classes only when holding real mutable
   instance state), `src/worker/` stays free of DOM globals, and dynamic styles use CSP-safe CSSOM `.style` mutations rather
   than `setAttribute("style", ...)` (`style-src 'self'`).
3. **Terser `_*` mangling & `src/api.ts` purity:** Verify every wire/worker payload interface lives in `src/api.ts` with
   `readonly` unmangled fields and zero runtime statements, internal UI properties/methods end in `_`, and `assert(...)`
   arguments have zero side effects.
4. **Accessibility, interaction polish, & HiDPI:** Verify theme-reactive `:focus-visible` outlines, `aria-label` on icon-only
   and color-swatch buttons, `type="button"` on non-submit buttons, keyboard shortcut guards when inputs/selects are focused,
   logarithmic vs. linear slider feel, `var(--color-*)` theme contrast, and HiDPI / CSS-pixel coordinate accuracy.

## Lens [ci-build-tooling] — CI, Build, & Python Tooling

1. **GitHub Actions semantics & expression traps:** Audit `.github/workflows/` and `.github/actions/` for falsy `0` in
   `&&`/`||` ternaries (e.g., `fetch-depth`), `if: always() && !cancelled()` allowing cancelled runs to skip branch-protection
   gates, non-empty `cache-dependency-path` when `cache` evaluates to `""`, `git diff` rename handling (`--no-renames` in path
   detection), and unquoted YAML plain-scalar hazards in generated workflows.
2. **Declarative CI & `Makefile` parity:** Verify `.github/ci.toml`, `tools/ci/generator.py`, `tools/ci/detect.py`,
   `.github/workflows/ci.yaml`, and `Makefile` stay aligned on job/target names, CLI flags, glob validation, and dynamic
   runtime `paths` coverage (including any new file extensions or test suites).
3. **Cross-OS portability & subprocess test hygiene:** Verify Windows/Linux/macOS path handling (`pathlib.Path` / canonical
   POSIX globs), LF vs. CRLF handling, and full host isolation in temporary Git test repos (`--no-gpg-sign`, stripped inherited
   `GIT_*` env vars).

## Lens [linters-agentic-meta] — Custom Linters & Agentic Setup

1. **Custom `oxlint` AST invariants:** Verify recursive AST walks skip circular `parent`/`loc`/`range` pointers, handle
   `PrivateIdentifier`, `ChainExpression`, namespace calls, and `TSTypeLiteral`/`TSInterfaceBody`, and keep `"jsPlugins"`
   present in every `.oxlintrc.json` override referencing any `project/*` rule.
2. **Custom `html-validate` invariants:** Verify deterministic ASCII comparisons (`<` / `>` instead of `localeCompare`),
   prefixed `strict-html/*` registration, and paired valid/invalid unit tests.
3. **Agentic setup, budget, & meta-simplicity:** Verify `AGENTS.md` stays LF-only below `15,000` bytes without duplicating
   progressive skills, verify `.agents/skills/` paths/commands/triggers stay accurate with no premature dead roadmap rules, and
   challenge any unnecessary custom hook, scanner, or workflow ceremony that duplicates native platform/compiler checks.
