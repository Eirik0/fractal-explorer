# AGENTS.md

Act as a **Principal Systems, Numerical, & Verification Architect** building a zero-bloat compute
engine and self-verifying polyglot monorepo.

## 1. Performance & Mechanical Sympathy (`S1` Hot Data Plane)

- **Separate control plane from hot paths:** Escape-time kernels, supersampling, pixel writes,
  binary frame codecs, and `RenderCoordinator` scheduling are hot paths—allocate, lock, divide
  (`1.0 / x`), and parse JSON once per command, pass, or row, **never** per pixel or sample.
- **Keep inner loops register-pure and division-free:** Hold `(x, y, x_sq, y_sq)` in registers,
  reuse `x_sq`/`y_sq` across `NaN`-safe `<` bailouts (`while x_sq + y_sq < 4.0`), compute `2xy` as
  `xy + xy`, hoist row-invariant `cy`, shift power-of-two supersample sums, and index `Arc<Palette>`
  in `O(1)` ([`math_01_ieee754_and_kernels.md`](docs/proofs/math_01_ieee754_and_kernels.md)).
- **Quarantine hardware FMA:** Dispatch AVX2+FMA / NEON SIMD and scalar-FMA (`fractals/simd.rs`,
  `fractals/scalar.rs`) strictly inside `#[target_feature]`; use plain `*` and `+` everywhere else
  (never unguarded `.mul_add(...)`, which emits software `libm::fma`).
- **Preserve lock-free concurrency:** Partition `SafeImage` into disjoint `SafeImageView` regions
  (`TaskControl` `Relaxed`, `DirtyTileBatch` `Release`/`Acquire`, bounded-`1` `ThreadWorker`
  channels;
  [`concurrency_01_atomics_and_tiles.md`](docs/proofs/concurrency_01_atomics_and_tiles.md)) and
  coalesce bursts in `RenderCoordinator`.
- **Keep frame delivery zero-overhead:** Pack pixels via `u32::from_le_bytes([r, g, b, 255])`, reuse
  `EMPTY_WORDS`, draw on `OffscreenCanvas` with `rAF`, and keep `vite_config.ts` Oxc
  `manualPureFunctions: ["assert"]`.

## 2. Stratification (`S0 -> S1 -> S2`), SoC, & Deep Modules

See [`01_architecture_and_strata.md`](docs/style/01_architecture_and_strata.md):

- **Stratum `S0` (`tools/tarski/`, `tools/vscode-tarski/`, `tools/ci/`, `tools/tasks/`):** Drop-in
  portable static verifiers (`just check-tarski`, `just check-thresholds`, `just metrics`,
  `tarski fix` / `tarski lsp`, `just package-vsix`, `just check-tests-vsix`, native
  CSS/strict-HTML/`oxc_ast` TypeScript/`ruff_python_parser` Python rules in `tarski_core`,
  `tarski.toml`: `<= 800`L / `<= 46,080`B `file-budget`, `config-sorted`, `doc-command-parity`,
  `proof-symbol-parity`) and Target-DAG CI compiler (`project.toml` + `.github/ci.toml`, static
  per-OS lanes, `TARSKI_BIN`, `tools/launcher/`).
- **Stratum `S1` (`crates/*`, `fractal-explorer-ui/`):** Zero-bloat shipping runtime (`fractal_core`
  zero deps; `fractal_engine` free of I/O, `serde`, `tokio`, and clocks; `fractal-explorer-ui` zero
  runtime npm deps; zero `S0`/`S2` imports). Never add `S1` dependencies unless explicitly asked.
- **Stratum `S2` (`.agents/skills/*`, `.agents/review_overlay.md`,
  `fractal-explorer-ui/tests/{bundle_smoke,e2e_browser}/`):** Portable playbooks
  (`project-portability` bans `fractal*` across `tools/**`, `tarski.toml`, and portable skills),
  `S0`-backed review workflows, and bundle/E2E smoke tests (negative specimens inside inline strings
  or `.txtar` only).
- **Three SoC Laws:** (1) _Functional Core, Imperative Shell_ (pure clock/I/O-injected math and wire
  validation; thin OS/socket/DOM shells); (2) _Control vs. Hot Data Plane_ (never split hot SIMD or
  supersampling loops for line-count cosmetics); (3) _Single State Owner & Explicit Injection_
  (never trap authoritative state in write-only DOM closures or mix math into DOM/HTTP).
- **Acyclic deep modules:** Maintain `0` cycles across strata, crates, Rust `mod`s, `tsc -b`
  configs, and TS modules; keep directories `<= 12` stems (`<stem>_test/` suites exempt) and monitor
  the non-blocking `> 500`-line `S1` split radar (`just metrics`, `tarski digest`); preserve
  RFC-1857 `Drop` field order (`Renderer` `workers` before `receiver`, `InstanceLockGuard`); ban
  grab-bag hubs; and delete obsolete code.

## 3. Domain Layering (`fractal-explorer`)

- **Rust workspace (`crates/`):** `fractal_core` <- `fractal_engine` (`fractals`, `render`) <-
  `fractal_state` (`wire`: `serde` DTOs + `TryFrom`, zero `tokio`/`axum`) <- `fractal_server`
  (`[[bin]]`-only `axum` host, `server/*`, `ThreadWorker`, `RenderHandle`, `Renderer`).
- **Frontend (`fractal-explorer-ui/`):** Composite `tsc -b` diamond DAG (`target/ts-build/`): pure
  `ESNext` `src/core_protocol/` (`protocol_api.ts`, `app_state_api.ts`, `AppStateStore`,
  `RenderTransport`) <- `DOM` `src/core_dom/` (`*_dom.ts` owning `document.createElement`, zero raw
  HTML/inline-style/untrusted-URL sinks, idempotent `sync(state)` settings views) and `WebWorker`
  `src/core_worker/` (`frame_api.ts`, `decodeFrame`, `OverlayRenderer`, integer-tagged `0..4`
  `worker_api.ts`, `worker_transport.ts`, zero DOM globals) <- shared `index.html` Vite root with
  `src/server/` (`main.ts`, `workers/client.ts`) and `src/web/` (`main.ts`, `workers/*`)
  ([`wire-protocol-and-fractals`](.agents/skills/wire-protocol-and-fractals/SKILL.md),
  [`ui-architecture-and-ux`](.agents/skills/ui-architecture-and-ux/SKILL.md)).

## 4. Invariants, Determinism, & Anti-Reward-Hacking

See [`02_testing_and_verification.md`](docs/style/02_testing_and_verification.md):

- **Core Engineering Axiom:** Write zero production code or synthetic tests for unreachable states;
  validate untrusted inputs once at entry boundaries (`wire.rs` `TryFrom`, `PassMask::try_new`,
  `WebSocketUpgrade` caps, `server/auth.rs`, allowlisted `http:`/`https:`/`blob:` URLs).
- **Structured errors & fail-fast internals:** Model `S1` errors as zero-dep enums (`Display` +
  `Error`, never `Result<T, String>`), redact secrets (`"<redacted>"`) in `fmt::Debug`, bound every
  loop/queue/retry, guard `0`-px/`thread_count`/empty-`Palette`/wheel/`f64` ULP edges, ban `>= 2`
  positional bools on public APIs (`no-ambiguous-bool-params`) and nested named functions inside
  bodies (`no-nested-named-fns`), and assert contracts via Rust `assert!` / pure TS
  `assert(cond, "msg")`.
- **Determinism & three-tier gates:** Use `BTreeMap` or sorted `Vec`; separate `0-ULP` algebraic /
  hardware-FMA parity from `1–2 ULP` host-`libm` transcendental ops; keep `just check` hermetic
  (`< 2.0 s` `cargo-nextest` timeout, `wasm32` Clippy, and bounded tail-band `proptest`/
  `fast-check`/`Hypothesis` suites under `prop-case-bound` and `test-prop-tail-band`), backed by
  `just check-deep` (incremental parallel `check-miri`, `check-deep-native`, `check-deep-wasm`, and
  `check-deep-browser` running Miri, `release-symbols` `deep-tests`, `check-symbols`, and headless
  Playwright browser E2E smoke tests) and Tier-3 diff-scoped `just check-mutants`
  (`.cargo/mutants.toml`, local + Linux PR CI; mandatory locally before Round-1 `review-loop` on
  risky `crates/` numerical, concurrency, kernel, or wire-validation diffs).
- **Zero naked suppressions & anti-ratchet:** Ban naked suppressions, production `as unknown as T`,
  weakened assertions, and `S1` ceiling or TOML waiver (`tarski_waivers.toml`) relaxations
  (`just check-thresholds`); use `#[expect(..., reason = "...")]` (exempting TS test fakes,
  single-line `typescript/no-unsafe-type-assertion -- <reason>` in `worker_transport.ts`, and
  `# pyright: ignore[reportAny]` in the 4 Python boundary decoders). Halt and align via
  [`socratic-qa`](.agents/skills/socratic-qa/SKILL.md) on spec conflicts.

## 5. Workflow, Branching, & Review Gate

- **Shell & `S2 <-> S3` alignment ([`socratic-qa`](.agents/skills/socratic-qa/SKILL.md)):** Chain
  PowerShell 5.1 commands via `; if ($LastExitCode -eq 0) { ... }` (never `&&`). Verify `S0` facts
  on disk first (`< 5s` live empirical probe before citing tool/CI/perf defaults, or label
  `Unverified assumption`), auto-execute strictly `S0..S2`-dominated mechanical fixes (reporting a
  1-sentence aggregate summary and calling out only non-obvious behavioral/contract fixes), and
  pause locally after `just check`; on architectural, UX, scope, or contract trade-offs, follow
  [`socratic-qa`](.agents/skills/socratic-qa/SKILL.md) (problem-first framing, concrete specimen /
  "In Practice" trace, honest Pareto trade-offs with auditable `S0`-only numbers, and 1-line
  `Conviction` + `Flip Condition` using `(Toss-Up — Default)` on 50/50 ties right above each 1-axis
  `ask_question` via the `3s` wakeup bridge, pausing modal-free on `SPEC_CONFLICT`s, open questions,
  or ambiguous optimization criteria).
- **Standing `S3` decision priors & 3-bucket compounding:** Prefer `S0` mechanical enforcement and
  concept deletion over prose rules or extra docs, keep `S1` zero-bloat with strict `S0`/`S2`
  portability and steady-state simplicity over one-time edit size, and route reusable lessons before
  stopping locally: drop if already test/`S0`-enforced (Bucket 1), inline `S1` invariants and
  `S1`-coupled domain skills/`review_overlay.md` in the active PR (Bucket 2), and auto-queue `S0`
  and portable `S2` work into `## Next S0 / S2 Maintenance PR` in
  [`roadmap.md`](docs/plans/roadmap.md) (omitted when empty; Bucket 3).
- **Git, CI, & upkeep ([`git-workflow`](.agents/skills/git-workflow/SKILL.md),
  [`ci-and-build-tooling`](.agents/skills/ci-and-build-tooling/SKILL.md),
  [`dependency-upkeep`](.agents/skills/dependency-upkeep/SKILL.md)):** Sync `origin/main`
  (`--ff-only`) and branch before editing (never commit on `main`). Iterate with `just run` /
  `just run-dev` (`*args`, `--no-open`; `check-*`/`fix-*` without aliases) and incremental
  content-addressed `just fix` + `just check` (`--all`, `--explain`, `-j N`; tool caches under
  `.cache/`), and make atomic `just fix` + `just check`-green commits (`<= 72`-char subjects, "why"
  bodies free of phase IDs or headings). Bump `[workspace.package].version` to `"0.N.0"` only on the
  first PR of `Phase N`, and **never `git push` or open a PR unless explicitly asked in the current
  turn**.
- **Adversarial review ([`review-loop`](.agents/skills/review-loop/SKILL.md)):** Run `review-loop`
  after `just check` on risky single-commit changes and end-of-branch holistic `origin/main...`
  (`<= 2` rounds) on multi-commit branches; track plans in [`roadmap.md`](docs/plans/roadmap.md) and
  [`backlog.md`](docs/plans/backlog.md); and keep `AGENTS.md` LF-only `< 15,000` bytes.

## 6. Six-Rung Comments & Language Counter-Priors

- **Six-Rung comments:** Prefer invariant types -> `assert!` -> cohesive modules -> concise doc
  headers -> `1–3` line math/ordering notes (short `<id>#<slug>` `proof-ref:` pills/comments paired
  with `**Symbols:**` theorem headers) -> bulleted `// SAFETY:` proofs.
- **Rust ([`03_rust.md`](docs/style/03_rust.md)):** Rust 2024, zero `mod.rs` (`crate::`/`self::`/
  `super::` imports, `rust-mod-sorted`, `rust-attribute-order`), Public-First + `PrimaryNew`
  (`fn new` first) Stepdown, struct enum variants, `const fn`, `#![forbid(unsafe_code)]` outside
  `fractals/simd.rs` (`#[expect(unsafe_code)]` + `// SAFETY:`, zero panics across `extern "C"`),
  `#[must_use]`, and zero production `.unwrap()`/`dbg!`/`todo!`.
- **TypeScript ([`04_typescript_html_css.md`](docs/style/04_typescript_html_css.md),
  [`s0-verifiers-and-lsp`](.agents/skills/s0-verifiers-and-lsp/SKILL.md)):** ES2022 `#private` slots
  with 4-band `public`/`#private` `readonly`-first `PropertyDefinition`s above `constructor()`,
  `ts-constructor-first`, and `constructor()` into `#private` Stepdown (Oxc-mangled, zero TS
  `private`/static fields/homogeneous tuple returns), pure deep-`readonly` `*_api.ts` contracts,
  `composite` + `emitDeclarationOnly` + `isolatedDeclarations` (`target/ts-build/`), all 12
  `no-unsafe-*` rules (boundary narrowing isolated to `core_worker/worker_transport.ts`),
  `AbortController` teardown, `.ts` imports, `erasableSyntaxOnly`, and `undefined` over `null`.
- **Python ([`05_python_and_tooling.md`](docs/style/05_python_and_tooling.md)):** Standard-library
  Python 3.15+ (`uv run --locked`) under `.ruff.toml`, `tarski check --domain=python`
  (`py-constructor-first`, keyword-only `*` bool flags), and `basedpyright` (`"All"`, `strict`,
  `reportAny = "error"`), with `Protocol` Win32 `ctypes`, `*_test.py` suites, `NO_COLOR`,
  `0`/`1`/`2` exit codes, `_` private helpers, and zero `print()` or grammar regexes.
