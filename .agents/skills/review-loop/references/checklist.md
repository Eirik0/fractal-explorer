# Empirical Review Rubric

Evaluate every touched and newly created file (plus immediate callers and sibling modules when boundaries shift) against
`AGENTS.md` and your assigned lens below. Populate exact `line_start`, `line_end`, and `symbol` (`""` for whole-file issues) on
every finding so cross-lens findings fuse deterministically.

## Classification Contract

- **Core Engineering Axiom & Reachability Proof (`reachability` required on every finding):**
  - If a situation **cannot** occur in real execution, we must **not** have production code or synthetic tests trying to
    anticipate or tolerate it. If a situation **can** occur in real execution, we must handle it cleanly at a single boundary
    with minimal ceremony.
  - Before reporting any bug, race, or missing guard, trace and cite the **exact end-to-end trigger path** in `reachability`
    (from a real user/OS/browser event through `fractal-explorer-ui` -> WebSocket -> Rust). Never fuzz internal structs in
    isolation with unreachable synthetic sequences (e.g., ~1,750 scroll-out steps to `f64::MAX`, `u32::MAX` color steps when UI
    clamps `[1, 1000]`, corrupted `127.0.0.1` binary frames, or duplicate settings already filtered by `ui.utils.ts`).
  - Distinguish _unreachable internal/loopback wire states_ (never guard) from _genuinely reachable user-authored formula
    strings_ (validate lex/parse/AST depth once at the parser boundary and return structured diagnostics).
  - When flagging dead/unreachable defensive code or duplicate cross-layer checks for **removal**, set `reachability` to
    explain why that state is unreachable (or already guarded upstream).
- **`auto_fix`:** End-to-end reachable bugs/races, split-brain state, dead or obsolete code/tests, **unreachable defensive
  guards or duplicate cross-layer clamping/deduplication (delete them)**, silent `undefined`/no-op returns masking internal
  invariants where `assert!` belongs, redundant struct fields, over-exposed `public`/`export` visibility, control-plane SLAP
  violations, comment bloat (restating signatures/test names, `# Panics` on obvious `assert!`, referencing previous behavior),
  and missing `const fn`, `#[expect(..., reason = "...")]`, or alphabetical `#[derive]`.
- **`needs_decision`:** User-visible UX behavior changes (e.g., slider scaling, zoom floor UX, default settings), wire-protocol
  or `ServerMessage` contract changes, or architectural trade-offs where neither option is strictly dominant. Always populate
  `recommendation` and 1–2 concrete `alternatives`.
- **Zero-noise discipline:** Respect `scope_note` strictly for settled product/UX choices, while never letting it excuse
  implementation flaws. If your assigned lens has no real issues, return `{"findings": []}`.

## Lens 1 — Systems, Concurrency, Math, & Lifecycle Races

1. **Hot-path mechanical sympathy:** Check escape-time kernels, supersampling, pixel writes, frame encoding/decoding, and
   worker scheduling for per-pixel/per-sample allocations, closures, locks, or divisions (`1.0 / x` or integer `/` instead of
   cached reciprocals, `mul_add`, or power-of-two shifts).
2. **Lock-free primitives over heavy sync:** Question any new `Mutex`, channel, or crate feature flag (`tokio`/`axum`) where
   `Atomic*` (`Ordering::Relaxed` / `Acquire` / `Release`) or existing event loops suffice.
3. **Single source of truth (no split-brain state):** Check whether state is shadowed across `main.rs`, `RenderHandle`,
   `Renderer`, `FrameState`, `SafeImage`, `Viewport`, or UI tabs, or whether initial values can drift out of sync with
   displayed controls.
4. **Cross-process & async lifecycle races:** Check multi-server startup/shutdown (`tools/launcher/`, `RenderHandle` `Drop`),
   WebSocket upgrade/close/reconnect transitions (cold connect, F5 refresh while idle, second-tab handoff, mid-render abort),
   and duplicate event filtering—**always inspect the UI emitter (`Viewport`, `mouse.controller.ts`, `ui.utils.ts`) first and
   never duplicate UI deduplication on the server**.
5. **Geometry, memory, & work-splitting invariants:** Verify `RenderWork::split` (`area > 1`), `RenderPass::samples_remaining`,
   `SafeImageView` disjoint bounds, non-empty `.slice()` vs. `EMPTY_WORDS` frame telemetry retention, `0`-pixel minimized
   window handling in `Viewport`, and `CartesianSpace` square-pixel, resize, and `f64` mantissa precision-floor math.

## Lens 2 — Relentless Simplification, SLAP, & Strict Layering

1. **Collapse indirection & field sprawl:** Check whether unpacked parameter lists or parallel fields can collapse into an
   existing cohesive type (`RenderConfig`, `FrameSnapshot`, `TaskContext`, `TaskControl`), or whether redundant derived fields
   or wrapper structs can be deleted.
2. **Two-tier Composed Method (SLAP) & module granularity:**
   - Require control-plane, lifecycle, compiler/AST, and UI setup functions to operate at one abstraction level (state
     mutations on the owning type; routers delegating to named methods). Target `b_eff in [4, 9]` logical modules per directory
     (`depth <= 3`, zero UI `index.ts` barrels) and evaluate splitting files exceeding `350` prod LOC (`500` presumptive)
     **only** when `0` invariant-bearing private fields are widened.
   - **Anti-bloat guardrails:** **Never** split register-resident hot loops (`escape_time`, `supersample`, perturbation delta,
     VM dispatch) into per-iteration helpers, and **never** extract single-caller pass-through wrappers that merely forward
     locals.
3. **Control-flow clarity & single-boundary ownership:** Verify early-return/`continue`/`break`/`let ... else` guard clauses
   are used for preconditions while `if ... else` is preserved for post-branch cleanup invariants, immutable value expressions,
   and symmetric domain splits. Flag clamping or deduplication duplicated across UI emitters and backend handlers.
4. **Delete newly obsolete code & synthetic tests:** Whenever a listener, state owner, or helper changes, inspect sibling files
   and unit tests for dead guards, unused traits, `.cspell.json` words, or synthetic multi-thousand-step tests.
5. **Trusted `127.0.0.1` loopback model:** Flag speculative wire `.is_finite()` checks, `f64::MAX` zoom-out overflow recovery,
   arbitrary upper caps (`MAX_IMAGE_DIMENSION`), or silent `return undefined` checks masking wire-lockstep bugs instead of
   failing fast with `assert(...)`.
6. **Strict unidirectional layering:** Verify core Rust modules (`fractals`, `render`) never reference `server` or external
   HTTP/wire crates (`axum`, `serde`), foundational modules (`cartesian_space`, `palette`, `safe_image`, `thread_worker`) never
   depend upward on `fractals` or `render`, `ui.utils.ts` owns all `createElement` calls, `style.css` owns layout,
   `src/worker/` stays free of `document`/`window` and DOM controllers, and `src/api.ts` preserves `readonly` unmangled purity.

## Lens 3 — Encapsulation, Idioms, Comment Hygiene, & UX

1. **Invariants by construction & minimal visibility:** Keep invariant-bearing fields private with `const fn` getters and
   private-`mod` directory facades; mark TS class/interface members `private` / `readonly` and unexport internal helpers when
   unused outside their module.
2. **Language idioms & honest signatures:**
   - Rust: struct-style enum variants, `let`-chains, alphabetical `#[derive(...)]`, `From` widening, narrow
     `#[expect(..., reason = "...")]` (never `#[allow]`), `.expect("lowercase reason")`, `test_` prefixes, and zero `mod.rs`.
   - TypeScript: explicit `.ts` relative imports, pure `assert(...)` arguments, `undefined` over `null`, explicit `: void` /
     return types, strict `PascalCase` without uppercase acronyms, and `const message: WorkerMessage = ...` before
     `postMessage`.
   - Python: strict annotations (`sys.exit` in entrypoints), explicit `ctypes` signature types for Win32 handles,
     `pathlib.Path` over `os.path`, deterministic stream closing/flushing, and zero `print()`.
3. **Cross-boundary symmetry & domain naming precision:** Verify symmetric concepts share matching names across Rust and
   TypeScript (`encode_frame`/`decodeFrame`, `render_id`/`renderId_`, `cursors`/`cursors_`, `splits`/`splits_`), and require
   exact mathematical/PL domain terms (_escape-time_ vs. _attractor convergence_, _holomorphic_ vs. _meromorphic_ vs.
   _non-analytic_, _reference orbit_ vs. _delta orbit_, _bytecode VM_ vs. _AST_).
4. **Comment & documentation hygiene:** Flag every comment that restates a signature, narrates obvious code or test names, adds
   `# Panics` boilerplate to self-evident `assert!` preconditions, or mentions previous/historical behavior. Verify
   `AGENTS.md`, skills, `.github/ci.toml` `paths` (plus generated `ci.yaml`), and `README.md` stay accurate when files or
   configs move.
5. **Interactive UX & edge-case polish:** Check logarithmic/linear slider sensitivity, keyboard `:focus-visible` accessibility,
   theme contrast (`var(--color-fg)` reactivity), HiDPI coordinate scaling, and focused unit tests for pure domain logic.

## Addendum [numerical-perturbation]

6. **Perturbation & extended-precision invariants:** Verify cancellation-free delta recurrences (never `(Z + dz)^2 - Z^2` in
   `f64`), canonical `FloatExp` normalization (`0` or `0.5 <= |m| < 1.0`), Pauldelbrot glitch detection + single-reference
   dynamic rebasing (`|Z + dz| < |dz|`) preserving monotonic `samples_remaining` accounting, validated series-approximation
   truncation bounds, and control-plane-only `Arc<ReferenceOrbit>` allocation polling `Interrupt::Cancel`.

## Addendum [formula-compiler-vm]

7. **Formula compiler, symbolic calculus, & VM soundness:** Verify compile-time-only symbolic differentiation and
   simplification; strict IEEE-754 `*` and `+` default VM lowering (`0-ULP` parity with `eval_ast` and native kernels, FMA
   gated behind explicit `OptFlags`); branchless `!(norm_sq < bailout_sq)` `NaN`/`Inf` bailout; `Copy` stack-resident VM state
   with zero heap symbols in `vm.rs`; and **post-differentiation polynomial soundness gating** (`FloodFill`/`MarianiSilver`
   interior skipping enabled **iff** lowered `F(z, c)` is a bivariate polynomial with `deg_z >= 2` and infinity bailout,
   falling back to `Scanline` for meromorphic, non-analytic, or transcendental maps).
