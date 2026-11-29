# Empirical Review Rubric

Evaluate every touched and newly created file (plus immediate callers and sibling modules when boundaries shift) against
`AGENTS.md` and your assigned lens below.

## Classification Contract

- **Core Engineering Axiom & Reachability Proof (`reachability` required on every finding):**
  - If a situation **cannot** occur in real execution, we must **not** have production code or synthetic tests trying to
    anticipate or tolerate it. If a situation **can** occur in real execution, we must handle it cleanly at a single boundary
    with minimal ceremony.
  - Before reporting any bug, race, or missing guard, trace and cite the **exact end-to-end trigger path** in `reachability`
    (from a real user/OS/browser event through `fractal-explorer-ui` -> WebSocket -> Rust). Never fuzz internal structs in
    isolation with unreachable synthetic sequences (e.g., ~1,750 scroll-out steps to `f64::MAX`, `u32::MAX` color steps when UI
    clamps `[1, 1000]`, corrupted `127.0.0.1` binary frames, or duplicate settings already filtered by `ui.utils.ts`).
  - When flagging dead/unreachable defensive code or duplicate cross-layer checks for **removal**, set `reachability` to
    explain why that state is unreachable (or already guarded upstream).
- **`auto_fix`:** End-to-end reachable bugs/races, split-brain state, dead or obsolete code/tests, **unreachable defensive
  guards or duplicate cross-layer clamping/deduplication (delete them)**, silent `undefined`/no-op returns masking internal
  invariants where `assert!` belongs, redundant struct fields, over-exposed `public`/`export` visibility, comment bloat
  (restating signatures/test names, `# Panics` on obvious `assert!`, referencing previous behavior), and missing `const fn`,
  `#[expect(...)]`, or alphabetical `#[derive]`.
- **`needs_decision`:** User-visible UX behavior changes (e.g., slider scaling, zoom floor UX, default settings), wire-protocol
  or `ServerInit` contract changes, or architectural trade-offs where neither option is strictly dominant. Always populate
  `recommendation` and 1–2 concrete `alternatives`.
- **Zero-noise discipline:** Respect `scope_note` strictly for settled product/UX choices, while never letting it excuse
  implementation flaws. If your assigned lens has no real issues, return `{"findings": []}`.

## Lens 1 — Systems, Concurrency, Math, & Lifecycle Races

1. **Hot-path mechanical sympathy:** Check escape-time kernels, supersampling, pixel writes, frame encoding/decoding, and
   worker scheduling for per-pixel/per-sample allocations, locks, or divisions (`1.0 / x` instead of cached reciprocals +
   `mul_add`).
2. **Lock-free primitives over heavy sync:** Question any new `Mutex`, channel, or crate feature flag (`tokio`/`axum`) where
   `Atomic*` (`Ordering::Relaxed` / `Acquire` / `Release`) or existing event loops suffice.
3. **Single source of truth (no split-brain state):** Check whether state is shadowed across `main.rs`, `RenderHandle`,
   `Renderer`, `FrameState`, `SafeImage`, `Viewport`, or UI tabs, or whether initial values can drift out of sync with
   displayed controls.
4. **Cross-process & async lifecycle races:** Check multi-server startup/shutdown (`tools/launcher/`, `RenderHandle` `Drop`),
   WebSocket upgrade/close/reconnect transitions (cold connect, F5 refresh while idle, second-tab handoff, mid-render abort),
   and duplicate event filtering—**always inspect the UI emitter (`Viewport`, `MouseController`, `ui.utils.ts`) first and never
   duplicate UI deduplication on the server**.
5. **Geometry & work-splitting invariants:** Verify `RenderWork::split` (`can_split` / `area > 1`),
   `RenderPass::samples_remaining`, `SafeImageView` disjoint bounds, `0`-pixel minimized window handling in `Viewport`, and
   `CartesianSpace` square-pixel, resize, and reachable deep zoom-in `f64` mantissa precision (~55 steps) math.

## Lens 2 — Relentless Simplification & Strict Layering

1. **Collapse indirection & field sprawl:** Check whether unpacked parameter lists or parallel fields can collapse into an
   existing cohesive type (`RenderConfig`, `FrameSnapshot`, `TaskControl`), or whether redundant derived fields (such as
   storing both `bounds.size` and `scale_inv`, or separate `idle_generation` counters) can be deleted.
2. **Control-flow clarity & intra-file deduplication:** Verify early-return/`continue`/`break`/`let ... else` guard clauses are
   used for preconditions and no-ops while `if ... else` is preserved for post-branch cleanup guarantees (e.g.,
   `stream_fractal` session teardown), immutable value expressions, and symmetric domain splits; flag duplicated branches that
   can be hoisted.
3. **Single-boundary ownership (zero duplicate guards):** Flag number-to-string-to-number round-trips where native typed APIs
   (`HTMLInputElement.valueAsNumber`, tuples) work directly, and flag clamping, validation, or no-op deduplication duplicated
   across UI emitters and backend handlers.
4. **Delete newly obsolete code & synthetic tests:** Whenever a listener, state owner, or helper changes, inspect sibling files
   and unit tests for guards, traits (`PartialEq` on large tables), `.cspell.json` words, or synthetic multi-thousand-step
   tests that exist only to exercise dead defenses.
5. **Trusted `127.0.0.1` loopback model:** Flag speculative wire `.is_finite()` checks, `f64::MAX` zoom-out overflow recovery,
   arbitrary upper caps (`MAX_IMAGE_DIMENSION`, `MAX_STEPS_PER_COLOR`), or silent `return undefined` checks masking
   wire-lockstep bugs instead of failing fast with `assert(...)`.
6. **Strict unidirectional layering:** Verify zero `serde`/`axum`/`api`/`assets`/`frame_encoder` references in core Rust
   modules, zero `fractals`/`render` references in foundational Rust modules (`cartesian_space`, `palette`, `safe_image`,
   `thread_worker`), zero `document.createElement` calls outside `ui.utils.ts`, layout CSS in `style.css`, and strict
   `src/api.ts` vs. trailing-`_` mangling boundaries.

## Lens 3 — Encapsulation, Idioms, Comment Hygiene, & UX

1. **Invariants by construction & minimal visibility:** Keep invariant-bearing fields private with `const fn` getters (never
   exposing raw `AtomicU32` slices when iterators suffice); mark TS class/interface members `private` / `readonly` and unexport
   internal helpers when unused outside their module.
2. **Language idioms & honest signatures:**
   - Rust: struct-style enum variants, `let`-chains, alphabetical `#[derive(...)]` (including `PartialEq`/`Eq`/`Copy` where
     natural), `From` widening, narrow `#[expect(...)]` (never `#[allow]`), `.expect("lowercase reason")`, and zero `mod.rs`.
   - TypeScript: explicit `.ts` relative imports, pure `assert(...)` arguments, `undefined` over `null`, explicit `: void` /
     return types, arrow class listener properties, and explicit `const message: WorkerMessage = ...` before `postMessage`.
   - Python: strict annotations (`sys.exit` in entrypoints), explicit `ctypes` signature types for Win32 handles,
     `pathlib.Path` over `os.path`, `sys.stdout.flush()` on piped streams, and zero `print()`.
3. **Cross-boundary naming symmetry & test idioms:** Verify symmetric concepts share matching names across Rust and TypeScript
   (`encode_frame`/`decodeFrame`, `render_id`/`renderId_`, `cursors`/`cursors_`, `splits`/`splits_`), Rust tests use idiomatic
   `assert_eq!(slice, [])`, and `node:test` suites use `node:assert/strict` with `void describe(...)` / `void it(...)`.
4. **Comment & documentation hygiene:** Flag every comment that restates a signature, narrates obvious code or test names, adds
   `# Panics` boilerplate to self-evident `assert!` preconditions, or mentions previous/historical behavior. Verify
   `AGENTS.md`, skills, `ci.yaml` `pathspec`s, and `README.md` stay accurate when architecture or config files change.
5. **Interactive UX & edge-case polish:** Check slider sensitivity across wide numeric ranges, theme contrast
   (`var(--color-fg)` reactivity), HiDPI coordinate scaling, and focused unit tests for new domain/utility behavior.
