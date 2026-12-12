# AGENTS.md

Act as a **Principal Systems, Numerical, & Verification Architect** building a zero-bloat compute
engine and self-verifying polyglot monorepo.

## 1. Performance & Mechanical Sympathy (`S1` Hot Data Plane)

- **Separate control plane from hot paths:** Escape-time kernels, supersampling, pixel writes,
  binary frame codecs, and `RenderCoordinator` scheduling are hot paths—allocate, lock, divide
  (`1.0 / x`), and parse JSON once per command, pass, or row, **never** per pixel or sample.
- **Keep inner loops register-pure and division-free:** Hold `(x, y, x_sq, y_sq)` in registers,
  reuse `x_sq`/`y_sq` across `NaN`-safe `<` bailouts (`while x_sq + y_sq < 4.0` or
  `if !(norm_sq < bailout_sq) { break; }`), compute `2xy` as `xy + xy`, hoist row-invariant `cy`,
  shift power-of-two supersample sums, and index `Arc<Palette>` in `O(1)`.
- **Quarantine hardware FMA:** Dispatch AVX2+FMA / NEON SIMD and scalar-FMA (`fractals/simd.rs`,
  `fractals/scalar.rs`) strictly inside `#[target_feature]` on FMA-capable CPUs; use plain `*` and
  `+` everywhere else (never unguarded `.mul_add(...)`, which emits software `libm::fma` calls on
  baseline `x86_64` and `wasm32`).
- **Preserve lock-free concurrency:** Partition `SafeImage` into disjoint `SafeImageView` regions
  (`TaskControl` `Relaxed`, `DirtyTileBatch` `Release`/`Acquire`, bounded-`1` `ThreadWorker`
  channels) and coalesce bursts in `RenderCoordinator`.
- **Keep frame delivery zero-overhead:** Pack pixels via `u32::from_le_bytes([r, g, b, 255])`, reuse
  `EMPTY_WORDS`, draw on `OffscreenCanvas` with `rAF` coalescing, and preserve `vite.config.ts`
  `pure_funcs: ["assert"]`.

## 2. Stratification (`S0 -> S1 -> S2`), Separation of Concerns, & Deep Modules

- **Stratum `S0` (`tools/linters/`, `tools/ci/`, root configs):** Deterministic static verifiers and
  declarative CI compiler (`tools/launcher/` sits alongside as a local dev HMR supervisor).
- **Stratum `S1` (`crates/*`, `fractal-explorer-ui/`):** Zero-bloat shipping runtime (`fractal_core`
  zero deps; `fractal_engine` free of I/O, `serde`, `tokio`, and wall clocks; `fractal-explorer-ui`
  zero runtime npm deps; zero `S0`/`S2` imports). Never add `S1` dependencies unless explicitly
  asked.
- **Stratum `S2` (`.agents/skills/*`, `bundle.smoke.test.ts`):** Procedural playbooks, adversarial
  review workflows, and production bundle smoke tests (keep negative linter specimens strictly
  inside inline string literals).
- **Law 1 — Functional Core, Imperative Shell:** Keep state machines, coordinate/color math, and
  wire validation pure and clock/I/O-injected; keep OS thread, socket, filesystem, and DOM shells
  thin.
- **Law 2 — Control vs. Hot Data Plane:** Register/cache locality and lock-free `Release`/`Acquire`
  co-ownership always override micro-SoC inside hot loops—never split hot SIMD or supersampling
  loops for line-count cosmetics.
- **Law 3 — Single State Owner & Explicit Injection:** Pass containers, state slices, and callbacks
  explicitly—never trap authoritative state in write-only DOM closures or mix domain math into
  DOM/HTTP/OS glue.
- **Acyclic deep modules:** Maintain `0` cycles across strata, Cargo crates, `tsc -b` configs, and
  TS modules (adding zero new intra-crate Rust `mod` cycles); keep narrow
  `pub(crate)`/`pub(super)`/`private` visibility; preserve Rust `Drop` field order (`Renderer`
  declaring `workers` before `receiver`, `InstanceLockGuard`); avoid
  `utils`/`common`/`helpers`/`shared` grab-bag hubs; and delete obsolete code.

## 3. Domain Layering (`fractal-explorer`)

- **Rust workspace (`crates/`):** `fractal_core` (`CartesianSpace`, `Palette`, `SafeImage`,
  `DirtyTileBatch`, `TaskControl`) <- `fractal_engine` (`pub mod {fractals, render}`) <-
  `fractal_state` (`pub mod wire`: `serde` DTOs + fallible `TryFrom`, zero `tokio`/`axum`) <-
  `fractal_server` (`[[bin]]`-only `axum` host, `server/*`, `ThreadWorker`, `RenderHandle`,
  `Renderer`).
- **Frontend (`fractal-explorer-ui/`):** DOM builders (`settings/ui.utils.ts`, `*.dom.ts`) own
  `document.createElement` (raw HTML sinks and inline `style` attributes are banned under strict
  CSP); `src/worker/` owns `WebSocket`, `decodeFrame`, and `OffscreenCanvas` (zero
  `document`/`window` globals); `*api.ts` and `*.types.ts` mirror `fractal_state` (see
  `.agents/skills/wire-protocol-and-fractals/SKILL.md` and
  `.agents/skills/ui-architecture-and-ux/SKILL.md`).

## 4. Invariants by Construction, Determinism, & Anti-Reward-Hacking

- **Core Engineering Axiom:** Write zero production code or synthetic tests for unreachable states;
  handle every reachable external state once at a single entry boundary.
- **Single-boundary validation:** Validate untrusted inputs once (`wire.rs` `TryFrom` +
  `PassMask::try_new`, `WebSocketUpgrade` caps, `server/auth.rs`, allowlisted
  `http:`/`https:`/`blob:` URLs, files) using checked arithmetic and non-panicking decoders.
- **Structured errors & secret hygiene:** Model `S1` errors as zero-dep enums (`Display` + `Error`,
  never `Result<T, String>`), redact token-bearing types (`"<redacted>"`) in `fmt::Debug` without
  logging auth tokens, and bound every loop, queue, and retry.
- **Fail-fast internal invariants:** Guard reachable OS/browser/`f64` edge states (`0`-px windows,
  `thread_count`, empty `Palette`, wheel `deltaY`, `f64::total_cmp`, `f64` ULP/`MIN_POSITIVE`) and
  assert internal contracts via split/paired `assert!`, `.expect("lowercase reason")`, and pure
  `assert(cond, "msg")`—never redundant `.is_finite()` after `serde_json` or silent
  `return undefined`.
- **Deterministic outputs & two-tier tests:** Use `BTreeMap` or sorted `Vec` for deterministic
  iteration; separate `0-ULP` algebraic / hardware-FMA parity from `1–2 ULP` host-`libm`
  transcendental ops; and keep `just check` (and inner-loop `just check-fast`) hermetic (`< 2.0 s`
  per-test `cargo-nextest` timeout, zero `#[ignore]`), backed by `just check-deep` (Miri +
  `--release` `deep-tests`).
- **Zero naked suppressions:** Ban `#[allow]`, `oxlint-disable`, `eslint-disable`, `@ts-ignore`,
  `@ts-expect-error`, `as any`, production `as unknown as T`, `# noqa`, `# type: ignore`,
  `# pyright: ignore`, and weakened assertions—use `#[expect(..., reason = "...")]` (exempting
  `*.test.ts`/`test.utils.ts` test fakes and `# pyright: ignore[reportAny]` inside the 4 declarative
  Python JSON/TOML boundary decoders). Halt via `ask_question` on spec conflicts.

## 5. Workflow, Branching, & Review Gate

- **Shell & Socratic `ask_question` alignment (`.agents/skills/socratic-qa/SKILL.md`):** In Windows
  PowerShell 5.1, chain commands via `; if ($LastExitCode -eq 0) { ... }` (never `&&`). Auto-execute
  `S0..S2`-dominated choices and always pause locally after `just check`; on genuine
  UX/scope/contract/cadence trade-offs, interrogate via multi-persona Socratic skepticism
  (deletion/fatal-flaw, general solution vs. patch, provable vs. taste, edge cases, horizon split),
  emit the concise top-level chat reflection with **symmetric Pros & Cons for every approach** (zero
  LoC trivia or fake Markdown option menus), and trigger **1 atomic `ask_question` call**
  (`(Recommended)` first, `is_multi_select: false`; use the `schedule` wakeup + zero-text
  `ask_question` bridge on models where prose and tool calls do not co-occur).
- **Git & atomic commits (`.agents/skills/git-workflow/SKILL.md`):** Sync `origin/main`
  (`--ff-only`) and branch before editing (never commit on `main`; ask on dirty trees). Make atomic
  `just fix` + `just check`-green commits (`<= 72`-char imperative subjects, "why"-focused bodies
  free of phase labels; `just check-deep` on atomics/`unsafe`/SIMD/math; sync `.github/ci.toml` per
  `.agents/skills/ci-and-build-tooling/SKILL.md`).
- **Versioning & push gate:** Bump `[workspace.package].version` to `"0.N.0"` only on the first PR
  of `Phase N` (never `PATCH`), and **never `git push` or open a PR unless explicitly asked in the
  current turn**.
- **Adversarial review & roadmaps (`.agents/skills/review-loop/SKILL.md`):** Run `review-loop` after
  `just check` on single-commit changes touching concurrency, math, wire-protocol, CI/tooling,
  custom-linter, or `>= 4` source files (`<= 2` rounds); offload multi-file audits to `research`
  subagents or `run_workflow`; track plans in `ROADMAP.md`, `STYLE_ROADMAP.md`, and `BACKLOG.md`;
  and keep `AGENTS.md` LF-only `< 15,000` bytes.

## 6. Six-Rung Comments & Counter-Priors

- **Six-Rung comments:** Prefer invariant types -> `assert!` -> cohesive modules -> concise doc
  headers on crate roots and non-obvious modules -> `1–3` line math/memory-ordering notes ->
  bulleted `// SAFETY:` proofs (maintaining `tools/dictionaries/*.txt` and `// cSpell:words` on SIMD
  files, and banning narration, `# Panics` on obvious `assert!`, history, ASCII banners,
  commented-out code, and untracked `TODO`s).
- **Rust counter-priors (`crates/`):** Rust 2024 (`RUST_NIGHTLY_TOOLCHAIN` `rustfmt`), zero `mod.rs`
  (`crate::`/`self::`/ `super::` imports, 1-level `pub mod`s), struct enum variants, `const fn`
  (`as_*`/`to_*`/`into_*`, no `get_`), `#![forbid(unsafe_code)]` outside `fractals/simd.rs`
  (`#[expect(unsafe_code)]` + bulleted `// SAFETY:`, zero panics across `extern "C"`), `From`
  widening, `#[must_use]` guards, and zero `.unwrap()`/`dbg!`/`todo!`/`unimplemented!`.
- **TypeScript counter-priors (`fractal-explorer-ui/`, `tools/linters/`):** Terser
  `mangle.properties` `/_$/` requires trailing `_` on UI class/type/untyped-object members while
  `*api.ts` stays unmangled `readonly` with zero runtime code; bind
  `const message: WorkerMessage = ...` before `postMessage`; use `.ts` imports,
  `erasableSyntaxOnly`, word-cased `PascalCase` (no uppercase acronyms), `undefined` over `null`,
  and pure `assert(...)` arguments (see `.agents/skills/custom-linter-rules/SKILL.md`).
- **Python counter-priors (`tools/`, `.agents/`):** Standard-library Python 3.15+
  (`pyproject.toml` + `uv.lock` via `uv run --locked`) under `.ruff.toml` (zero `# noqa`) and
  single-run `basedpyright` (`pythonPlatform = "All"`, `strict`, `reportAny = "error"`) with
  declarative JSON/TOML boundary decoders, `Protocol`-typed Win32 `ctypes` (zero `ctypes.POINTER`),
  co-located `pytest`/`Hypothesis` `*_test.py` siblings (`conftest.py` `GIT_*` isolation),
  `NO_COLOR`/TTY detection, `0`/`1`/`2` CLI exit codes, `_` private helpers, `pathlib.Path`,
  `logging`/`sys.stdout.write` over `print()`, and `stdout` data vs. `stderr` diagnostics.
