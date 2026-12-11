# Empirical Review Rubric

Evaluate every touched and newly created file (plus immediate callers and siblings when boundaries
shift) against `AGENTS.md` and your assigned lens below. Populate exact `line_start`, `line_end`,
and `symbol` (`""` for whole-file issues) on every finding so cross-lens findings fuse
deterministically.

## Classification Contract

- **Core Engineering Axiom & Reachability Proof (`reachability` required on every finding):**
  - If a situation **cannot** occur in real execution, we must **not** have production code or
    synthetic tests trying to anticipate or tolerate it. If a situation **can** occur in real
    execution, we must handle it cleanly at a single boundary with minimal ceremony.
  - Before reporting any bug, race, or missing guard, trace and cite the **exact end-to-end trigger
    path** in `reachability` (from a real user/OS/browser/CI event through the real call chain).
    Never fuzz internal structs in isolation with unreachable synthetic sequences (e.g., bypassing
    fallible `fractal_state/src/wire.rs` boundary parsing to pass unchecked values directly into
    domain constructors, speculative `.is_finite()` checks after `serde_json`, corrupted
    server-to-worker binary frames, or duplicate settings already filtered by DOM builders).
  - When flagging dead/unreachable defensive code or duplicate cross-layer checks for **removal**,
    set `reachability` to explain why that state is unreachable (or already guarded upstream).
- **`auto_fix`:** End-to-end reachable bugs/races, split-brain state, dead or obsolete code/tests,
  **unreachable defensive guards or duplicate cross-layer clamping/deduplication (delete them)**,
  silent `undefined`/no-op returns masking internal invariants where `assert!` belongs, new naked
  lint/type suppressions (`#[allow]`, `oxlint-disable`, `@ts-ignore`, production `as unknown as T`,
  `# noqa`, `# type: ignore`, `# pyright: ignore`—exempting minimal test-fake casts in `*.test.ts` /
  `*_test.ts` and `test.utils.ts`, plus `# pyright: ignore[reportAny]` inside the 4 declarative
  Python JSON/TOML boundary decoders `tools/ci/decoders.py`, `review_loop/decoders.py`,
  `git_guard.py`, and `ask_guard.py`) or silent test-assertion weakening, redundant struct fields or
  genuine Separation-of-Concerns entanglement (mixing pure domain math into DOM/HTTP/OS glue or
  trapping authoritative state in write-only closures), `Result<T, String>` in `S1` APIs,
  over-exposed `pub`/`public`/`export` visibility (never widening Rust items to `pub`/`pub(crate)`
  solely for `#[cfg(test)]` child modules, while preserving TypeScript `export` on live pure helpers
  directly tested by `*.test.ts` / `*_test.ts`), new intra-crate/module dependency cycles, comment
  bloat (operational narration, `# Panics` on obvious `assert!`, ASCII banners, commented-out code
  blocks, naked `TODO`s), missing bulleted `// SAFETY:` precondition proofs, and missing `const fn`,
  `#[expect(..., reason = "...")]`, or alphabetical `#[derive]`.
- **`needs_decision`:** User-visible UX behavior changes, wire-protocol or `ServerMessage` contract
  changes, **over-engineered `S1` runtime abstractions or custom glue duplicating native
  single-language compiler/linter/platform features**, or architectural trade-offs where neither
  option is strictly dominant. Always populate `recommendation` and 1–2 concrete `alternatives`.
- **Stratum Skepticism & Zero-Noise Discipline:** Treat `user_goal` strictly as the user's desired
  product or verification outcome, respecting `approved_decisions`. Keep `S1` shipping crates and UI
  strictly zero-bloat, while recognizing that isolated Stratum `S0` (`tools/`) static verification,
  `repo_lint.toml`-driven cross-language analyzers, and universal/metamorphic/mutation oracles are
  first-class monorepo guarantees when native single-language tools cannot express them. If your
  assigned lens has no genuine issues, return `{"findings": []}`.
- **Phased Roadmap & Live-Config Alignment:** `AGENTS.md` and `.agents/skills/*` track the
  **currently enforced** toolchain and language configs on disk, updating phase-by-phase as
  scheduled migrations (`STYLE_ROADMAP.md` / `ROADMAP.md`) land. When reviewing roadmap or
  style/proof specifications (`STYLE_ROADMAP.md`, `ROADMAP.md`, `docs/{style,proofs}/**`), evaluate
  target laws and specimens on their architectural/mathematical soundness and internal
  consistency—never flag planned designs (or untouched skills scheduled for later phases) for
  diverging from active pre-migration bindings. When reviewing code or skill commits, key
  syntax/tooling mechanics strictly to the live config on disk (never demanding premature
  `#private`, `snake_case` renames, `*_test.*` extractions, or `just` invocations ahead of their
  migration commit, and flagging any `S1` commit that bundles `S0` threshold or rule-severity
  relaxations).

## Lens [simplification-architecture] — Separation of Concerns, Deep Modules, & Stratum Isolation

1. **Parnas secret-hiding, Separation of Concerns (Three SoC Laws), & state cohesion:**
   - Check whether unpacked parameter lists or parallel fields can collapse into an existing
     cohesive type (`RenderConfig`, `FrameSnapshot`, `TaskContext`, `TaskControl`), whether
     redundant derived fields can be deleted, or whether genuine multi-concern state sprawl should
     split along a clean domain secret—**while preserving** Rust borrow-splitting companion views
     (`SafeImage`/`SafeImageView`/`DirtyTileBatch`), parameter bundles (`TaskContext`), single-`Arc`
     packing (`TaskControl`), `Option<Product>` invariants (`ViewportState`), actor/channel handles
     (`RenderHandle`), and **both explicit and implicit RFC-1857 `Drop` field destruction order**
     (`InstanceLockGuard`, `ThreadWorker`, and `Renderer` declaring `workers` before `receiver`).
   - Check the **Three Universal SoC Laws**: (a) _Functional Core, Imperative Shell_ (pure
     deterministic state machines/math decoupled from threads, sockets, clocks, and DOM), (b)
     _Control Plane vs. Hot Data Plane_ (**never** split register-resident hot loops like
     `escape_time`, SIMD batches, `supersample`, or border-trace inner loops in the name of
     micro-SoC), and (c) _Single State Owner & Explicit Container Injection_ (flag domain math mixed
     into DOM builders, HTTP response building mixed into auth token state, scattered global
     `document.querySelector` calls, or authoritative UI state trapped in write-only DOM closures).
2. **Composed Method (SLAP) & Ousterhout Deep Modules:**
   - Require control-plane, lifecycle, CI/tooling, and UI setup functions to operate at one
     abstraction level (state mutations on the owning type; routers delegating to named helpers).
   - Flag grab-bag modules (`utils`/`common`/`helpers`/`shared` hubs) that accumulate unrelated
     responsibilities regardless of LOC, split multi-concern test suites exceeding `~500` LOC along
     production-module boundaries (`<= 12` logical stems never excuses multi-module test grab-bags,
     while cohesive single-module table/property suites stay together), and evaluate splitting files
     exceeding `350` prod LOC (`500` presumptive) **only** when `0` invariant-bearing private fields
     are widened (`<= 12` logical stems on general module directories while allowing `0`-file parent
     folders and exempting horizontal peer-family/plugin directories, zero artificial pass-through
     folder sharding, and zero intra-package barrels)—preserving legitimate domain/actor facade
     methods (`RenderHandle`, `mount*Settings`, partial-application AST visitors) and pure helpers
     exported for `*.test.ts` / `*_test.ts`.
3. **Control-flow clarity & single-boundary ownership:** Verify
   early-return/`continue`/`break`/`let ... else` guard clauses for preconditions while preserving
   `if ... else` for post-branch invariants, value expressions, and symmetric splits. Flag clamping
   or deduplication duplicated across UI emitters and backend handlers.
4. **Delete newly obsolete code, zero-production-caller exports, & synthetic tests:** Whenever a
   listener, state owner, config, or helper changes, inspect sibling files and tests for dead
   guards, unused traits, orphaned interfaces, modules/types/methods with zero reachable production
   call chain or speculative `Phase N+2+` scaffolding (even when exercised by unit tests), unused
   `.cspell.json` / `tools/dictionaries/*.txt` entries, or synthetic unreachable-state tests.
5. **Single-boundary validation, bounded resources, localhost/subprocess security, & fail-fast
   internals:** Verify untrusted external inputs (HTTP/WebSocket payloads via
   `fractal_state/src/wire.rs` `ClientCommand` `TryFrom` + `PassMask::try_new`, `WebSocketUpgrade`
   `256 KiB` frame/message and bounded write-buffer caps, `fractal_server/src/server/auth.rs`
   `Host`/`Origin`/cookie/constant-time checks with `#[cfg(debug_assertions)]`-only dev proxy,
   strict CSP/`nosniff`/`Referrer-Policy` headers, allowlisted `http:`/`https:`/`blob:` URL schemes
   before dynamic sinks, imported files) are validated once at the entry boundary using
   checked/overflow-safe arithmetic and total (non-panicking) decoders without duplicating UI
   clamping inside domain hot paths; require explicit `%SystemRoot%\System32\...` full paths for
   Windows system-binary spawns (never falling back to unqualified executable names subject to Win32
   `CreateProcessW` `CWD` search); verify every loop, queue, and retry has an explicit upper bound;
   require custom `"<redacted>"` `fmt::Debug` on capability/token types and never log launch tokens;
   and flag speculative `.is_finite()` checks after `serde_json`, hand-duplicated cross-language
   protocol/frame magic constants where a shared source exists, or silent `return undefined` checks
   masking internal lockstep bugs instead of failing fast with split single-condition `assert(...)`
   (pairing producer/consumer codec assertions).
6. **Acyclic strata (`S0 -> S1 -> S2`), triangular DSMs, & `unsafe`/FFI isolation:** Verify zero
   dependency cycles across strata, Cargo workspace crates (`fractal_core` <- `fractal_engine` <-
   `fractal_state` <- `fractal_server`), `tsc -b` packages, and TS modules (`import/no-cycle`) with
   no new intra-crate Rust `mod` cycles; zero `S1` imports from `S0`/`S2` (and `tools/repo-lint`
   excluded from root `[workspace] members`); `#![forbid(unsafe_code)]` on all non-dispatch
   crates/modules with audited `#[expect(unsafe_code)]` and bulleted `// SAFETY:` proofs confined
   strictly to `fractals/simd.rs` runtime dispatch (and planned Wasm FFI, with zero panics unwinding
   across `extern "C"`); DOM builder isolation (`eslint/no-restricted-properties`); `style.css`
   layout ownership; `src/worker/` isolation from `document`/`window`; and `*api.ts` `readonly`
   zero-runtime contract purity.
7. **Scoped wheel-reinvention skepticism:** Challenge speculative `S1` runtime abstractions, extra
   `S1` dependencies, or custom glue that duplicates native single-language compiler/linter/platform
   features (`rustc`, `clippy`, `oxlint`, `knip`, `ruff`, GitHub branch protection) as
   `needs_decision` with the native alternative—without penalizing isolated `S0` cross-language
   verifiers or formal proof documentation that native single-language tools cannot enforce.

## Lens [idioms-tests-docs] — Encapsulation, Ordering, Idioms, Oracles, & Six-Rung Docs

1. **Invariants by construction, exhaustiveness, & minimal visibility:** Keep invariant-bearing
   fields private with `const fn` getters and 1-level domain `pub mod` exports
   (`pub(crate)`/`pub(super)` for internal helpers; keep `fractal_server` `[[bin]]`-only without
   exposing internal session/auth test helpers publicly, and prefer `Cell<T>` over contagious
   `&mut self` ripple for thread-local counters/state); avoid wildcard `_ =>`, bare `default:`,
   silent `..` destructuring wildcards on fully bound internal structs, or `#[non_exhaustive]` on
   internal `S1` enums and discriminated unions; model recoverable `S1` errors as structured enums
   implementing `Display` + `Error` (`Clone, Eq, PartialEq` on pure validation/CLI enums; `Debug` +
   `Error::source()` chaining on `serde_json`/`io::Error` wrappers—never `Result<T, String>`);
   prefix module-internal Python helpers/types with `_` while reserving leading `_` strictly for
   unused bindings in Rust and TypeScript (never `_helper()` on used private functions); and on
   newly authored definitions, prefer invariant-bearing domain types (`NonZeroU32`, `PassMask`,
   `Duration`, `Size`, `Point`) and natural English qualifiers (`cssWidth` vs. `backingWidth`, or
   units on ambiguous raw constants like `IDLE_TIMEOUT_MS`) where bare numbers could be confused
   (without demanding Hungarian `_px`/`_rad`/`_ulp` suffix tables or TS `number & { brand }`
   wrappers), prefer drop-safe lifecycle field order
   (`Config -> Handles -> Mutable State -> Caches`, never disturbing explicit/implicit `Drop` order
   or `#[repr(C)]`/SIMD layouts; all TS class `PropertyDefinition`s above `constructor()` in
   `readonly`-first order with `readonly` data and optional `#private` `readonly` `rAF` callbacks
   before mutable data), and keep `pub`/`export` functions & methods above private ones (`pub` >
   `pub(crate)`/`pub(super)` > `private` across both free functions and `impl` methods in Rust) with
   same-visibility-tier, same-receiver per-block `caller` above `callee` (co-locating
   `struct + impl` groups and respecting `macro_rules!`, companion views, callback value references,
   bottom `#[cfg(test)]` Rust `impl` helpers, function-boundary-stopped JS/TS TDZ, Python
   import/definition-time helpers, and bottom `if __name__ == "__main__":`) without demanding
   wholesale reordering of untouched pre-SG-3 modules.
2. **Language idioms & honest signatures:**
   - Rust: struct-style enum variants, `let`-chains, alphabetical `#[derive(...)]`, `C-CONV`
     prefixes (`as_*`/`to_*`/`into_*`, no `get_`), static `Send + Sync` witnesses on shared core
     types, `#[must_use]` on RAII guards (**flag** immediate-drop `let _ = guard;`!), `From`
     widening, narrow `#[expect(..., reason = "...")]` (never `#[allow]`),
     `.expect("lowercase reason")`, `crate::`/`self::`/`super::` intra-crate import prefixes, and
     zero `mod.rs`.
   - TypeScript: explicit `.ts` relative imports, pure `assert(...)` arguments, `undefined` over
     `null`, explicit `public`/`private` + `: void` / return types, word-cased `PascalCase` without
     uppercase acronyms, direct returns from exhaustive `switch` branches, `AbortController`
     (`{ signal }`) teardown on re-mountable/reconnecting listeners, and
     `const message: WorkerMessage = ...` before `postMessage`.
   - Python: Python 3.15+ (`pyproject.toml` + `uv.lock`, single-run `basedpyright`
     `pythonPlatform = "All"`, `strict`, and `reportAny = "error"`), declarative JSON/TOML boundary
     decoders, explicit `ctypes` `Protocol` signatures for Win32 APIs (zero `ctypes.POINTER`),
     co-located `pytest`/`Hypothesis` `*_test.py` siblings, `NO_COLOR`/TTY detection, `0`/`1`/`2`
     CLI exit codes, `pathlib.Path` over `os.path`, deterministic stream closing/flushing, `stdout`
     data vs. `stderr` diagnostics on structured CLIs, `sys.exit` in CLI entrypoints, and zero
     `print()` or `# noqa`.
3. **Cross-boundary symmetry, numeric bound parity, & domain naming precision:** Verify symmetric
   concepts share matching names and bidirectional numeric bound parity (`UI == server` limits
   across `wire.rs`, `render/config.rs`, `*api.ts`, and `settings/*.ts`) across Rust and TypeScript
   (`encode_frame`/`decodeFrame`, `max_iterations`/`maxIterations`, `pass_mask`/`passMask`,
   `render_id`/`renderId_`, `cursors`/`cursors_`, `splits`/`splits_`, `completed`/`completed_`) and
   use exact mathematical and systems terminology.
4. **Six-Rung comment & documentation integrity:** Flag operational narration restating
   code/signatures, `# Panics` prose on self-evident `assert!` calls, historical changelog comments,
   ASCII divider banners, commented-out code blocks, and untracked `TODO`s, while preserving concise
   module doc headers on crate roots and non-obvious modules (never demanding filler headers on
   self-explanatory files, and keeping `[Symbol]` and `doc-ref:` references accurate when written),
   bulleted `// SAFETY:` proofs, and concise (`1–3` line) numerical/memory-ordering notes. Verify
   `README.md`, `ROADMAP.md` (collapsing completed phases to 1 line, matching
   `[workspace.package].version` `0.N.0` to the active phase, and parking unscheduled ideas in
   `BACKLOG.md`), `BACKLOG.md`, task-runner help, `AGENTS.md`, `.agents/skills/`, and branch commit
   messages (`<= 72`-char imperative subjects and "why"-focused bodies free of ephemeral
   phase/roadmap labels) stay accurate when controls, tabs, commands, or module paths change on
   disk.
5. **Determinism, hermetic `< 2.0 s` tests, & universal oracles:** Flag non-deterministic
   `HashMap`/`HashSet` iteration order reaching serialized JSON, codegen, diagnostics, or IDs
   (require `BTreeMap`/`BTreeSet` or sorted `Vec`), and separate `0-ULP` IEEE-754 algebraic /
   hardware-FMA parity from `1–2 ULP` host-`libm` transcendental ops
   (`sin`/`cos`/`ln`/`atan2`/`powf`) plus `NaN`-safe `<` bailouts (`while norm_sq < bailout_sq` or
   `if !(norm_sq < bailout_sq) { break; }`), `f64::total_cmp`, and exact non-lossy float literals.
   Verify non-trivial logic, concurrent state machines, error boundaries, and wire/state contracts
   have hermetic, fast (`< 2.0 s`), deterministic tests (strict `0`-socket/`0`-sleep purity and
   sandboxed `HOME`/`APPDATA`/`XDG`/`GIT` env in library crates; ephemeral `127.0.0.1:0` loopback
   and `temp_dir` allowed in host-binary `fractal_server` tests, cross-leaf equivalence tests placed
   in the owning parent module rather than importing sibling leaf modules sideways, plus algebraic,
   stateful transition-trace, and non-panicking parser totality invariants where applicable) with
   zero new naked suppressions, weakened assertions, or synthetic unreachable-state tests.

## Lens [systems-concurrency-math] — Systems, Concurrency, & Numerical Performance

1. **Hot-path mechanical sympathy & SIMD parity:** Check escape-time kernels, runtime-dispatched
   AVX2+FMA / NEON SIMD + scalar-FMA parity (`fractals/simd.rs` and `fractals/scalar.rs`),
   supersampling, `DirtyTileBatch` pixel writes, frame encoding/decoding, and `RenderCoordinator`
   worker scheduling for per-pixel/per-sample allocations, closures, locks, divisions (`1.0 / x` or
   integer `/` instead of cached reciprocals or power-of-two shifts), or unintended software
   `libm::fma` calls on baseline targets.
2. **Lock-free primitives over heavy sync:** Question any new `Mutex` (especially `Mutex<primitive>`
   or `Rc<Mutex<...>>` where atomics belong), channel, or crate feature flag (`tokio`/`axum`) where
   `Atomic*` (`Ordering::Relaxed` / `Acquire` / `Release`) or existing event loops suffice. Verify
   memory ordering pairs are consistent and minimal (no mixed `SeqCst` stores with `Relaxed` loads).
3. **Single source of truth (no split-brain state):** Check whether runtime config or render state
   is shadowed across `main.rs`, `RenderHandle`, `Renderer`, `RenderCoordinator`, `FrameState`,
   `SafeImage`, `Viewport`, or `client.worker.ts` (e.g., stale `ServerInit` on refresh/handoff or
   trailing commands causing redundant render restarts).
4. **Cross-process & async lifecycle races:** Check multi-server startup/shutdown
   (`tools/launcher/`, `RenderHandle` `Drop`), WebSocket upgrade/close/reconnect transitions (cold
   connect, F5 refresh while idle, second-tab handoff, mid-render abort), and duplicate event
   filtering—**always inspect the UI emitter first and never duplicate UI deduplication on the
   server**.
5. **Geometry, memory, binary frames, & work-splitting invariants:** Verify `RenderWork::split`
   (`area > 1`), `YieldBudget` / `StepOutcome::Yield` cooperative resume semantics,
   `RenderPass::samples_remaining` monotonicity, `SafeImageView` disjoint bounds and
   `DirtyTileBatch` `Release`/`Acquire` flushing, `PackedCellGrid` 2-bit bit-packing,
   `server/frame_encoder.rs` <-> `worker/frame.decoder.ts` header/word-stride/endianness lockstep,
   non-empty `.slice()` vs. `EMPTY_WORDS` telemetry retention, `0`-pixel minimized window handling
   in `Viewport`, and `CartesianSpace` square-pixel, upward `+Im(c)`, resize, translate, and `f64`
   mantissa precision-floor math.

## Lens [ui-layout-css-a11y] — UI Architecture, Layout Stability, CSS, & Accessibility

1. **Layout stability & visual hierarchy:** Verify dynamic controls (adding/removing palette stops,
   switching fractal parameters) never shift sibling buttons or sections unexpectedly; verify
   multi-row settings stay grouped in `.setting-control` / `.settings-group` with clear `3:1` intra-
   vs. inter-setting spacing rhythm and no ad-hoc borders, uneven grids, or CSS placed in unrelated
   stylesheet sections.
2. **Client-vs-server ownership & UI module boundaries:** Verify the 5-tab split (`General`,
   `Fractal`, `Render`, `Overlay`, `Colors`) keeps client-only settings out of server renders/wire
   protocol, DOM builder modules contain strictly DOM construction helpers, single-instance
   controllers use plain `mount*` / `initialize*` functions (classes only when holding real mutable
   instance state), `src/worker/` stays free of DOM globals, and dynamic styles use CSP-safe CSSOM
   `.style` mutations rather than `setAttribute("style", ...)` (`style-src 'self'`).
3. **Active bundler encapsulation & `*api.ts` purity:** Verify wire/worker payload interfaces live
   in `*api.ts` with `readonly` unmangled fields and zero runtime statements, UI class/type members
   obey active `.oxlintrc.json` / `vite.config.ts` encapsulation rules, and `assert(...)` arguments
   have zero side effects.
4. **Accessibility, stacking tokens, interaction polish, & HiDPI:** Verify theme-reactive
   `:focus-visible` outlines, `aria-label` on icon-only and color-swatch buttons, `type="button"` on
   non-submit buttons, keyboard shortcut guards when inputs/selects are focused, logarithmic vs.
   linear slider feel, `var(--color-*)` theme contrast, `--z-*` stacking-context tokens
   (`isolation: isolate`), `prefers-reduced-motion` / `prefers-reduced-transparency` /
   `forced-colors` fallbacks on new translucent/animated chrome, and HiDPI / CSS-pixel coordinate
   accuracy.

## Lens [ci-build-tooling] — CI, Build, & Python Tooling

1. **GitHub Actions semantics & expression traps:** Audit `.github/workflows/` and
   `.github/actions/` for falsy `0` in `&&`/`||` ternaries (e.g., `fetch-depth`),
   `if: always() && !cancelled()` allowing cancelled runs to skip branch-protection gates, non-empty
   `cache-dependency-path` when `cache` evaluates to `""`, `git diff` rename handling
   (`--no-renames` in path detection), and unquoted YAML plain-scalar hazards in generated
   workflows.
2. **Declarative CI & task-runner parity:** Verify `.github/ci.toml`, `tools/ci/generator.py`,
   `tools/ci/detect.py`, `.github/workflows/ci.yaml`, `mise.toml`, `rust-toolchain.toml`,
   `pyproject.toml`, and the root task runner (`justfile`) stay aligned on exact `X.Y.Z` tool
   versions, job/recipe names, CLI flags (`just --dump`), glob validation, and dynamic runtime
   `paths` coverage (including any new file extensions or test suites).
3. **Cross-OS portability & subprocess test hygiene:** Verify Windows/Linux/macOS path handling
   (`pathlib.Path` / canonical POSIX globs), LF vs. CRLF handling, cross-platform `basedpyright`
   (`"pythonPlatform": "All"`), and full host isolation in temporary Git test repos
   (`--no-gpg-sign`, stripped inherited `GIT_*` env vars, `git diff --output=` over PowerShell `>`).

## Lens [linters-agentic-meta] — Custom Linters & Agentic Setup

1. **Custom `oxlint` AST invariants:** Verify recursive AST walks skip circular
   `parent`/`loc`/`range` pointers, handle `PrivateIdentifier`, `ChainExpression`, namespace calls,
   and `TSTypeLiteral`/`TSInterfaceBody`, scope AST rule exemptions (such as `allowEstreeVisitors`)
   via `.oxlintrc.json` path `overrides` rather than unconditional heuristics active on
   `fractal-explorer-ui/`, and keep `"jsPlugins"` present in every `.oxlintrc.json` override
   referencing any `project/*` rule.
2. **Custom `html-validate` invariants:** Verify deterministic ASCII comparisons (`<` / `>` instead
   of `localeCompare`), prefixed `strict-html/*` registration, and paired valid/invalid unit tests.
3. **Agentic setup, specimen isolation, & anti-reward-hacking:** Verify `AGENTS.md` stays LF-only
   below `15,000` bytes without duplicating progressive skills, `.agents/skills/` and
   `.agents/hooks.json` paths/commands/test targets stay synchronized with `justfile` and
   `.github/ci.toml` with no dead links, negative linter specimens stay inside inline strings or
   `.txtar` archives, and zero new naked suppressions enter the repository.
