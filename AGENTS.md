# AGENTS.md

## Engineering Philosophy & Non-Negotiable Principles

Act as a **Systems-Minded Numerical Graphics Engineer**. Every architectural, algorithmic, and stylistic choice is governed by
four non-negotiable engineering laws:

### 1. Performance & Mechanical Sympathy Are Paramount

- **Separate control plane from hot paths:** Escape-time loops, supersampling, pixel writes, frame encoding/decoding, and
  worker scheduling are hot paths. Perform allocations (`Vec`, `Arc`, `HashMap`, `String`), mutex locks, divisions (`1.0 / x`),
  and JSON parsing once per command, pass, or row—**never** per pixel or sample.
- **Keep inner loops scalar, branch-light, and division-free:** Hold iteration state in registers (`x`, `y`, `x_sq`, `y_sq`);
  reuse `x_sq` and `y_sq` across bailout (`x_sq + y_sq < 4.0`) and updates (`x_sq - y_sq + c.x`); compute `2xy` as `xy + xy`;
  hoist row-invariant `cy`; pre-compute `scale_inv`; average power-of-two supersample sums via bit-shifts; and color iterations
  via `O(1)` slice indexing into `Arc<Palette>`. Use runtime-dispatched hardware AVX2+FMA / NEON SIMD + scalar-FMA kernels
  (`fractals/simd.rs` and `fractals/scalar.rs`) on FMA-capable CPUs and plain `*`/`+` on baseline CPUs without hardware FMA
  (never calling portable `mul_add` outside `#[target_feature]`, which invokes software `libm::fma`).
- **Preserve lock-free concurrency and work stealing:** Partition pixel buffers spatially via disjoint `SafeImageView` regions,
  encapsulate `TaskControl` atomics (`Ordering::Relaxed`), keep `ThreadWorker` channels bounded to capacity `1`, steal work by
  splitting the active worker (`can_split_above`) with the largest `samples_remaining`, and coalesce burst commands while
  draining cancelled workers.
- **Maintain zero-overhead client delivery:** Pack pixels as `u32::from_le_bytes([r, g, b, 255])` matching `ImageData`
  `Uint32Array` byte order, reuse `EMPTY_WORDS` when cursor/split counts are zero, render on `OffscreenCanvas` inside
  `src/worker/client.worker.ts` with `requestAnimationFrame` coalescing, and preserve Terser `_*` mangling and `pure_funcs`
  stripping.

### 2. Relentless Simplification, SLAP, & Zero Dependency Bloat

- **Zero new dependencies by default:** Do **not** add Cargo crates, npm packages, or Python libraries unless explicitly asked.
  The UI has **zero** runtime dependencies, Python uses only the standard library, and Rust uses explicit `tokio`/`axum`
  features (`clippy::cargo` denies duplicate crate versions unless allowlisted in `.clippy.toml`).
- **Solve concrete problems, never hypothetical ones:** Avoid speculative traits, registries, event buses, or framework
  abstractions. Flatten control flow with early-return/`continue`/`break`/`let ... else` guards for preconditions and no-ops
  (keeping `if ... else` for post-branch invariants, value expressions, and symmetric splits), place state mutations as methods
  on the owning struct, shrink state surfaces, and delete dead code outright.
- **Native-first minimalism:** Before proposing any custom hook, scanner, codec, or abstraction, verify whether a native
  platform, browser, compiler, or linter mechanism (GitHub branch protection, `rustc`, `oxlint`, `clippy`, `ruff`,
  `make check`, Web APIs) already solves the goal with zero custom glue.
- **Two-tier Composed Method (SLAP) vs. flat hot kernels:** Decompose control-plane orchestrators, constructors, and DOM/wire
  handlers to a single level of abstraction within `.clippy.toml` (`<= 80` lines, cognitive complexity `<= 15`, `<= 5` args,
  type complexity `<= 150`), `.oxlintrc.json` (`<= 65` lines, modified complexity `<= 10`, depth `<= 3`, `<= 5` params), and
  `.ruff.toml` (`<= 45` statements, complexity `<= 10`, `<= 5` args/returns). **Never** split inner per-pixel or supersample
  hot loops into non-inlined helpers that spill FP registers or slow debug builds.
- **Module granularity & cohesion:** Target `4..9` cohesive files per directory at depth `<= 3` (never create UI `index.ts`
  barrels). Keep modules single-responsibility even below `350` LoC, and split larger files (`350–500` LoC) only along cohesive
  boundaries that widen **zero** private fields.

### 3. Strict Unidirectional Layering

- **Rust workspace crate layering (`crates/`):** Enforce unidirectional layering natively across Cargo workspace crates:
  `fractal_core` (zero deps, flat root exports: `CartesianSpace`, `Palette`, `SafeImage`, `DirtyTileBatch`, `TaskControl`) <-
  `fractal_engine` (`pub mod {fractals, render}`: kernels, `PackedCellGrid`, `RenderTask`, `YieldBudget`, and runtime-agnostic
  `RenderCoordinator`; depends only on `fractal_core`) <- `fractal_state` (`pub mod wire`: `serde`/`serde_json` DTOs and
  fallible `TryFrom` in `wire.rs`, zero `tokio`/`axum`) <- `fractal_server` (`axum` HTTP/WebSocket,
  `server/{assets,auth,frame_encoder,instance}.rs`, `ThreadWorker`, `RenderHandle`, thin `Renderer`, `main.rs`).
- **UI & Web Worker separation (`.agents/skills/ui-architecture-and-ux/`):**
  - `index.html` defines only static shell landmarks; `style.css` owns layout, `:focus-visible`, and `:root` `--color-*` vars.
  - `settings/ui.utils.ts` and component-scoped `*.dom.ts` modules own **all** `document.createElement` calls
    (`eslint/no-restricted-properties`); raw HTML sinks (`innerHTML`, `outerHTML`, `insertAdjacentHTML`) are banned.
  - `src/worker/` (`client.worker.ts`, `frame.decoder.ts`, `overlay.renderer.ts`) owns the `WebSocket`, frame decoding, and
    `OffscreenCanvas` rendering (`document` and `window` globals banned).
  - `src/api.ts` and `src/*.types.ts` own pure contracts (`src/api.ts` has **zero** runtime executable code); `viewport.ts`,
    `mouse.controller.ts`, `keyboard.controller.ts`, `settings/controller.ts`, and `settings/*.settings.ts` own main-thread UI
    state and `WorkerMessage` dispatch.

### 4. Invariants by Construction & Reachability-Driven Enforcement

- **Core Engineering Axiom:** If a situation **cannot** occur in real execution, do **not** write production code or synthetic
  tests to anticipate or tolerate it. If a situation **can** occur in real execution, handle it cleanly once at a single
  boundary.
- **Validate untrusted boundaries once; fail fast internally:** Keep struct fields private when maintaining invariants
  (`CartesianSpace`, `Palette`, `SafeImage`, `PassMask`, `TaskControl`), expressing internal and wire-lockstep preconditions
  with `assert!(...)` / `.expect("lowercase reason")` / `unreachable!("reason")` in Rust and `assert(condition, "message")` in
  TS:
  - Normalize, clamp, and deduplicate user events **once** at the UI source (`Viewport`, `mouse.controller.ts`,
    `keyboard.controller.ts`, `ui.utils.ts`), and validate untrusted external inputs (HTTP/WebSocket boundaries via
    `fractal_state/src/wire.rs` `TryFrom` + `PassMask::try_new`, `WebSocketUpgrade` size bounds, `server/auth.rs`
    `Host`/`Origin`/cookie checks, URLs, imported files) **once** via fallible boundary parsing before constructing domain
    types—never duplicating UI clamping inside domain hot paths.
  - Deduplicate on the server only reachable cross-reconnect or precision-floor no-ops (`SetSize`, `Pan`, `Zoom`, `ResetView`).
  - Guard reachable OS, browser, hardware, or `f64`-precision states (`0`-pixel minimized windows in `Viewport`, `thread_count`
    vs. `max_threads`, empty-`Palette` white fallback, fast wheel `deltaY`, and per-pixel `f64` precision/underflow
    bounds)—never speculative `.is_finite()` checks after `serde_json` or silent `return undefined` masking internal lockstep
    bugs.
- **Two-tier deterministic verification & unweakened gates:** Keep `100%` of fast tests deterministic and always-on in
  `make check` (`< 2.0 s` debug `cargo test`, zero `#[ignore]`), backed by `make check-deep` (Miri atomic/SIMD checks plus
  `--release` `deep-tests` numerical oracles). Never relax linter/compiler configs, add broad suppressions, or pad
  `.cspell.json` with abbreviations.

---

## Alignment, Branching, Review Gate, & Workflow

Always use `Makefile` targets (on Windows PowerShell, chain with `; if ($LastExitCode -eq 0) { ... }`, never `&&`):

- **Upfront design alignment:** Whenever a request involves genuine UX, layout, architecture, or multi-option trade-offs—or
  asks for thoughts/options—briefly summarize the trade-offs and proactively invoke `ask_question` with `(Recommended)` first
  instead of waiting to be prompted.
- **Branching & atomic commits (`.agents/skills/git-workflow/`):** Never commit on `main`. Check `git status -sb`, sync `main`
  (`--ff-only` from `origin/main`), and branch fresh before editing; ask first on dirty trees or unmerged branches. Split work
  into local `make check`-green atomic commits (`--amend` / `--fixup` + `--autosquash`) with self-contained commit messages
  (never cite ephemeral phase, step, or roadmap labels). Bump `[workspace.package].version` in `Cargo.toml` to `"0.N.0"` on the
  first PR of `ROADMAP.md` `Phase N` (never bump `PATCH` manually), and **never `git push` or open PRs unless explicitly asked
  in that turn** (always pause locally first).
- **Checks & builds (`.agents/skills/ci-and-build-tooling/`):** Run `make fix`, then `make check` before every commit (plus
  `make check-deep` when touching atomics, `unsafe`, or SIMD/numerical kernels; keep `.github/ci.toml` `paths` synced). Use
  `make build-server-dev` / `make build-server-release` (`make check-embed` if `fractal_explorer.exe` is locked); never expect
  `make run-server-*` to exit synchronously.
- **Dynamic review gate (`.agents/skills/review-loop/`):** Required after `make check` on single-commit changes touching
  concurrency, numerical/math, wire-protocol, CI/tooling, custom-linter, or `>= 4` source-code files (`<= 2` rounds, skipping
  Round 2 on clean or test/doc/help-only fixes; ask if borderline). On multi-commit tasks (`>= 2` commits), align upfront via
  `ask_question` (`(Recommended)` first) between set-and-forget holistic-only (`origin/main...`), tiered per-step + holistic
  (`"flash"`/`"inherit"`), per-commit interactive control, or `make check`-only. Pass only product intent in `user_goal` and
  explicit user choices in `approved_decisions`, verify `reachability` against the Core Engineering Axiom, and ask
  `needs_decision` items via `ask_question`.
- **Context-window budget, roadmaps, & progressive skills:** Offload multi-file audits to `research` subagents or
  `run_workflow`. Collapse completed `ROADMAP.md` phases to a 1-line entry under `## Completed Phases`, delete standalone
  roadmaps once complete, and park unscheduled ideas in `BACKLOG.md`. Keep `AGENTS.md` strictly LF (`\n`, zero `\r`) below the
  `15,000`-byte hard cap, pushing domain procedures into `.agents/skills/` (`git-workflow`, `review-loop`,
  `wire-protocol-and-fractals`, `ui-architecture-and-ux`, `ci-and-build-tooling`, `custom-linter-rules`).

---

## Strict Coding & Style Standards

- **Formatting, spelling, & comments:** Maximum **127 characters** per line (`make fix`). Use complete words in
  `tools/dictionaries/*.txt` (wired via `.cspell.json` `dictionaryDefinitions`) and file-local `// cSpell:words` headers on
  SIMD intrinsic modules. Comments must explain only non-obvious math or invariants—never restate signatures, narrate obvious
  code/tests, add `# Panics` on obvious `assert!`, or reference prior behavior.
- **Rust (`crates/`, `Cargo.toml`):** Rust 2024 (`Makefile` pinned `RUST_NIGHTLY_TOOLCHAIN` `rustfmt`). **Never create `mod.rs`
  files**—place `foo.rs` alongside `foo/bar.rs`, keeping foundational vocabulary crates flat (`fractal_core`) and exposing
  1-level semantic domain modules (`pub mod {fractals, render}`, `pub mod wire`) on multi-domain crates without root re-export
  soup. Use `let`-chains, **struct-style enum variants (`Variant { field: Type }`)**, `const fn` on pure constructors/getters,
  `test_`-prefixed `#[test]` functions, and alphabetical `#[derive(Clone, Copy, Debug, Eq, PartialEq)]`. Centralize versions in
  `[workspace.dependencies]`, enforce workspace `unsafe_code = "deny"` (`#![forbid(unsafe_code)]` on non-dispatch modules,
  isolating audited `#[expect(unsafe_code)]` solely to runtime SIMD dispatch in `fractals/simd.rs`) plus
  `clippy::{all, pedantic, nursery, cargo}` and `cargo doc --no-deps` under `-D warnings`. Widen numbers via `From`
  (`f64::from(x)`—never `as`); reserve `as` strictly for bounded narrowing paired with
  `#[expect(clippy::cast_possible_truncation, reason = "...")]` (`#[allow]` is denied). Never call `.unwrap()`, `dbg!`,
  `todo!`, or `unimplemented!`—use `.expect("lowercase invariant")` and `let _ = ...`.
- **TypeScript, HTML, & CSS (`fractal-explorer-ui/`, `tools/linters/`):**
  - **Terser `_*` mangling & `src/api.ts` (CRITICAL RELEASE INVARIANT):** `vite.config.ts` mangles every property ending in `_`
    (`regex: /_$/`), enforced by `project/mangling-underscore`. Wire/Worker/storage/FFI contracts **must** live in `*api.ts`
    with `readonly` unmangled fields and **zero** runtime statements; everywhere else in UI production code, class/type members
    **must** end in `_` (`worker_`, `state_`, `sendColorSettings_()`), returning tuples from internal helpers with zero
    `static` members.
  - **Modules, types, & `assert`:** Only `.ts` files (`project/no-js-files`), explicit `.ts` relative imports, inline `type`
    specifiers, and `erasableSyntaxOnly` (`project/no-ts-enum`—use string constants in `*.types.ts`). **Never put side effects
    inside `assert(...)`** (`project/no-side-effect-assert`, stripped by Terser `pure_funcs`). Use `node:assert/strict` and
    `void describe(...)` / `void it(...)` in `*.test.ts`, explicit `public`/`private` + `readonly`, explicit return types,
    exhaustive `switch`es, `undefined` over `null`, bracket access on index signatures, `const message: WorkerMessage = ...`
    before `postMessage`, zero `console.*`, and `project/identifier-case` (`kebab-case` files, `strictCamelCase` vars/fns,
    `PascalCase` types without uppercase acronyms, `UPPER_CASE` top-level primitive `const`s).
  - **HTML & CSS (`.htmlvalidate.json`, `.stylelintrc.json`):** `kebab-case` IDs/classes, explicit `type="button"`,
    `aria-label` on icon-only controls, `<main>` landmark, `strict-html/no-inline-script`, `strict-html/attr-sorted`,
    `project/no-inline-style-attribute`, and `stylelint-config-recess-order` (CSSOM `.style` in TS only for dynamic user
    colors/gradients or `:root` `--color-*`, preserving strict `style-src 'self'` CSP).
- **Python, TOML, & Markdown:** Python 3.15+ standard-library-only (`.ruff.toml`, `basedpyright` `strict`, docstrings `D`, full
  types `ANN`, `logging`/`sys.stdout.write` over `print()`, `pathlib` over `os.path`); schema-validated TOML (`tombi`); single
  `#` heading (`MD041`) and explicit code-fence language tags (`MD040`) in Markdown (`.rumdl.toml`).
