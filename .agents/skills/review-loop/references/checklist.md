# Empirical Review Rubric

Evaluate every touched and newly created file (plus immediate callers and sibling modules when boundaries shift) against
`AGENTS.md` and your assigned lens below.

## Classification Contract

- **`auto_fix`:** Unambiguous bugs, race conditions, duplicate message/render-cancellation storms, split-brain state, dead or
  obsolete code left behind by a refactor, redundant clamping or struct fields, over-exposed `public`/`export` visibility with
  zero external callers, speculative `.is_finite()` or anti-DoS caps violating the `127.0.0.1` loopback model, comment bloat
  (restating signatures/test names, `# Panics` on obvious `assert!`, or referencing previous behavior), missing `const fn` or
  alphabetical `#[derive]`, and leftover `dist/` artifacts.
- **`needs_decision`:** User-visible UX behavior changes (e.g., slider scaling, default settings), wire-protocol or
  `ServerInit` contract changes, or architectural trade-offs with genuine pros and cons. Always populate `recommendation` and
  1–2 concrete `alternatives`.
- **Zero-noise discipline:** Respect `scope_note` strictly. Never invent hypothetical threats, external-network attack vectors,
  new dependencies, or style preferences absent from `AGENTS.md`. If your assigned lens has no real issues, return
  `{"findings": []}`.

## Lens 1 — Systems, Concurrency, Math, & Lifecycle Races

1. **Hot-path mechanical sympathy:** Check escape-time kernels, supersampling, pixel writes, frame streaming, and worker
   scheduling for per-pixel/per-sample allocations, locks, or divisions (`1.0 / x` instead of cached reciprocals + `mul_add`).
2. **Lock-free primitives over heavy sync:** Question any new `Mutex`, channel, or crate feature flag (`tokio`/`axum`) where
   `Atomic*` (`Ordering::Relaxed` / `Acquire` / `Release`) or existing event loops suffice.
3. **Single source of truth (no split-brain state):** Check whether state is shadowed across `main.rs`, `RenderHandle`,
   `Renderer`, `SafeImage`, `Viewport`, or UI tabs, or whether initial values can drift out of sync with displayed controls.
4. **Cross-process & async lifecycle races:** Check multi-server startup readiness (`tools/launcher/`), WebSocket upgrade/close
   transitions, and whether duplicate browser events (`resize`, clamped `input`, pointer events) dispatch unchanged messages
   that cancel active `16x16` supersample renders.
5. **Geometry & work-splitting invariants:** Verify `RenderWork::split`, `RenderPass::samples_remaining`, `SafeImageView`
   disjoint bounds, `0`-pixel window guards, and `CartesianSpace` aspect/zoom/resize math.

## Lens 2 — Relentless Simplification & Strict Layering

1. **Collapse indirection & field sprawl:** Check whether unpacked parameter lists or parallel fields can collapse into an
   existing cohesive type (`RenderConfig`, `TaskControl`), or whether redundant derived fields (like storing both `scale` and
   `scale_inv`) can be deleted.
2. **Eliminate round-trips & duplicate guards:** Flag number-to-string-to-number round-trips where native typed APIs
   (`HTMLInputElement.valueAsNumber`, tuples) work directly, and flag clamping duplicated in both caller and helper.
3. **Delete newly obsolete code in sibling files:** Whenever a listener, state owner, or helper moves (e.g., attaching pointer
   events to `#fractal-canvas` instead of `globalThis`), inspect sibling files (`settings/controller.ts`, callers) for guards,
   listeners, exports, or `.cspell.json` words that became dead as a side effect.
4. **Trusted `127.0.0.1` loopback model:** Flag speculative `.is_finite()` checks, arbitrary upper caps (`MAX_IMAGE_DIMENSION`,
   `MAX_COLOR_STOPS`), or defensive wrappers guarding impossible local states.
5. **Strict unidirectional layering:** Verify zero `serde`/`axum`/`api` imports in core Rust modules, zero
   `document.createElement` calls outside `ui.utils.ts`, layout/sizing CSS in `style.css` rather than inline `.style`, and
   strict `*api.ts` vs. trailing-`_` mangling boundaries.

## Lens 3 — Encapsulation, Idioms, Comment Hygiene, & UX

1. **Invariants by construction & minimal visibility:** Keep invariant-bearing fields private with `const fn` getters; mark TS
   class members `private` / `readonly` and unexport internal helpers when unused outside their module.
2. **Language idioms & honest signatures:**
   - Rust: struct-style enum variants, `let`-chains, alphabetical `#[derive(...)]` (including `PartialEq`/`Eq`/`Copy` where
     appropriate), `From` widening, `.expect("lowercase reason")`, and zero `mod.rs` files.
   - TypeScript: pure `assert(...)` arguments, `undefined` over `null`, `event.button !== 0` primary pointer checks, passive
     scroll containers, and explicit `const message: WorkerMessage = ...` before `postMessage`.
   - Python: honest return annotations (`Launcher` returning `int`, `sys.exit` in entrypoints), `pathlib.Path` over string path
     concatenation, `sys.stdout.flush()` on piped log streams, and clean error logging without uncaught tracebacks.
3. **Comment & documentation hygiene:** Flag every comment that restates a signature, narrates obvious code or test names, adds
   `# Panics` boilerplate to self-evident `assert!` preconditions, or mentions previous/historical behavior. Verify `AGENTS.md`
   and `README.md` stay accurate when architecture changes.
4. **Interactive UX & edge-case polish:** Check slider sensitivity across wide numeric ranges (e.g., logarithmic vs. linear),
   theme contrast (`var(--color-fg)` reactivity), file-path/extension edge cases (dotfiles, directory dots, uppercase
   extensions), and focused unit tests for new domain/utility behavior.
