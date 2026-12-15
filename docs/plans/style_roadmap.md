# Style Guide, Domain Proofs, & Static Verification Roadmap

Transitional execution ledger for the 5-guide style corpus (`docs/style/01..05_*.md`), deductive
domain proof corpus (`docs/proofs/*.md`), isolated Stratum `S0` static verifiers
(`tools/repo_lint` + `tools/py_repo_lint`), polyglot toolchain pinning, and 3-milestone codebase
hardening—executed immediately after Phase 2a (`crates/` Cargo workspace, AVX2/NEON SIMD dispatch,
`RenderCoordinator`, and two-tier `check-deep`) and retired at the end of `SG-3b-2` right before
Phase 2b (`tsc -b` composite `core-{protocol,dom,worker}` UI packages and `AppStateSnapshot`).

---

## 1. Governing Architecture & Core Laws (Canonicalized in `docs/style/01..05`)

All normative architectural laws, verification tiers, and language rules established across
Milestones `SG-1..SG-3` live canonically in [`AGENTS.md`](../../AGENTS.md) and `docs/style/`:

- **Strata (`S0 -> S1 -> S2 -> S3`), Import Matrix, Three SoC Laws, File Budgets, & Six-Rung
  Comments:** See [`01_architecture_and_strata.md`](../style/01_architecture_and_strata.md).
  - `S0` (`tools/repo_lint`, `tools/py_repo_lint`, `tools/linters`, `tools/ci`) compiles and
    self-tests first (`just check-s0`), gating `S0 U S1 U S2` without entering `S1`'s lockfile.
  - `S1` (`crates/*`, `fractal-explorer-ui/`) ships zero bloat (`fractal_core` zero deps;
    `fractal_engine` zero I/O/`serde`/`tokio`/clocks; `fractal-explorer-ui` zero runtime npm deps).
  - `S2` (`AGENTS.md`, `docs/*`, `.agents/skills/*`, `bundle_smoke_test.ts`) owns review steering,
    non-blocking telemetry (`just metrics`, including the `> 500`-line `S1` production split radar),
    and bundle smoke suites.
  - Hand-authored tracked files stay within a single `read_file` window (`<= 800` lines and
    `<= 46,080` bytes, excluding lockfiles, generated `.github/workflows/ci.yaml`, and emitted
    `*_api.ts`), guarded under `repo_lint.toml` `[[thresholds]]`.
- **Co-Located `*_test.{rs,ts,py}` & `<stem>_test/` Suites, Four-Command Cadence, & Anti-Ratchet
  Thresholds:** See [`02_testing_and_verification.md`](../style/02_testing_and_verification.md).
  - Production modules contain zero inline test blocks, pairing with `<stem>_test.*` siblings or
    `<stem>_test/` multi-file test directories (exempt from parent `12`-stem ceilings), single
    `tests/it/main.rs` integration roots, and `repo_lint check-thresholds --base <ref>`.
- **Rust 2024, 3-Tier Public-First + `PrimaryNew` Stepdown, Outer Attribute Order, & SIMD/FMA
  Quarantine:** See [`03_rust.md`](../style/03_rust.md).
- **TypeScript 7, ES2022 `#private` 4-Band Class Layout, `*_api.ts` Contracts, & 12-Rule
  `no-unsafe-*`:** See [`04_typescript_html_css.md`](../style/04_typescript_html_css.md).
- **Python 3.15+ (`uv.lock`), `"All"` `basedpyright` (`reportAny`), `NO_COLOR`, & Target-DAG CI:**
  See [`05_python_and_tooling.md`](../style/05_python_and_tooling.md).

---

## 2. Practical Style Guides (`docs/style/`), Domain Proofs (`docs/proofs/`), & `AGENTS.md`

```text
docs/
├── plans/                                 # Project roadmaps & unscheduled idea backlog
│   ├── roadmap.md                         # Sequenced 10-phase product & architecture roadmap
│   ├── style_roadmap.md                   # Transitional style migration ledger (retired SG-3b-2)
│   └── backlog.md                         # Unscheduled feature, UX, & agentic workflow ideas
├── style/                                 # 5 plain-English guides with inline rationales
│   ├── 01_architecture_and_strata.md      # S0->S1->S2 strata, Import Matrix, SoC laws, budgets
│   ├── 02_testing_and_verification.md     # *_test siblings, host_packages, ULP/trace/mutants
│   ├── 03_rust.md                         # Rust 2024, 100-col/2-space, Stepdown, SIMD/SAFETY
│   ├── 04_typescript_html_css.md          # TS 7, #private, *_api.ts, Worker/DOM, CSS/ARIA
│   └── 05_python_and_tooling.md           # uv.lock, basedpyright All, pytest, NO_COLOR, CI
└── proofs/                                # Deductive domain & concurrency proofs (short IDs)
    ├── math_01_ieee754_and_kernels.md     # math_01: ULP floor, exp zoom, FMA, open-mapping
    └── concurrency_01_atomics_and_tiles.md # concurrency_01: SafeImage Release/Acquire & yield
```

- **Bidirectional Proof Parity (`doc-ref: <id>#<slug>` & `proof-symbol-parity`):** Proof filenames
  under `docs/proofs/` carry unique `<domain>_<NN>` IDs (`math_01`, `concurrency_01`), cited via
  canonical short `doc-ref: <id>#<slug>` anchors, while every `##` theorem heading carries a live
  non-test source citation and AST-verified `**Symbols:**` inventory.
- **Scannable Root `AGENTS.md` (`< 15,000` bytes LF-only):** Reflects live enforced state on disk
  without duplicating micro-syntax rules enforced by `S0` linters.

---

## 3. Polyglot Toolchain, CI Hygiene, & Stratum `S0` Verifier Summary

- **Pinned 4-OS Toolchains & Binary-Only `justfile`:** Exact `X.Y.Z` semver parity across
  `rust-toolchain.toml`, `mise.toml` + `mise.lock`, `.github/ci.toml`, and `release.yaml`, paired
  with `cmd.exe /d /c` fast-spawning `just` recipes (`just run` / `just run-dev` aliases with
  `*args` forwarding, `--no-open` dev launcher support, and inner-loop `just check-fast` running
  `oxlint` and native workspace `clippy` while deferring `S0` `cargo doc` to `check-s0` / `check`).
- **`S0` Verifier Subsystems (`tools/repo_lint/` + `tools/py_repo_lint/` + `tools/linters/`):**
  1. `topology`: Strata isolation, intra-crate Rust `mod` cycle detection, `S1` dependency bounds,
     `<= 800`-line / `<= 46,080`-byte `file-budget`, `<= 12`-stem directory caps, `<stem>_test.*`
     and `<stem>_test/` co-located test verification, `config-sorted`, 4-way `toolchain-parity`,
     `AGENTS.md` byte budget, `markdown-links`, and `doc-command-parity`.
  2. `outline`: Top import bands, `rust-mod-sorted`, `rust-attr-order`, 3-tier Public-First +
     `PrimaryNew` / `ts-constructor-first` / `py-constructor-first` Call-DAG Stepdown, `<= 100`-col
     doc fences, AST-verified `[Symbol]` doc links, canonical short `doc-ref:` grammar, and
     bidirectional `proof-symbol-parity`.
  3. `hygiene`, `thresholds`, `symbols`, `contracts`, `metrics`, & `digest`: Inline-test and
     non-hermetic library-test bans, zero naked suppressions, `no-ambiguous-bool-params`,
     `rust-split-assert`, `no-nested-named-fns`, `check-thresholds`, cross-arch `check-symbols`,
     `emit-contracts`, and `just metrics` / `repo_lint digest` telemetry (including the `> 500`-line
     `S1` production split radar).

---

## 4. Sequenced 3-Milestone Implementation Plan

Every commit across Milestones `SG-1` through `SG-3` stays independently green under `just fix` and
`just check` (plus `just check-deep` when touching `crates/`), updating governance and skills in
lockstep with live enforced state on disk.

### Milestone SG-1 — Polyglot Toolchain, Fast `justfile`, `uv.lock`, `knip.json`, & `cargo-nextest`

- [x] **Provision exact-pinned 4-OS toolchains (`rust-toolchain.toml`, `mise.toml` + `mise.lock`),
      `knip.json`, & binary-only `justfile`:** Synced exact `X.Y.Z` Rust, Node 26, Python 3.15,
      `uv`, `just`, `cargo-deny`, and `cargo-nextest` versions across `mise.toml`,
      `.github/ci.toml`, and `release.yaml`, replacing `Makefile` with `cmd.exe /d /c`-compatible
      `justfile` recipes and `.venv`-safe `clean-all`.
- [x] **Migrate Python to `uv.lock` + `"All"` `basedpyright` (`reportAny`) + `pytest`/`Hypothesis`,
      implement `NO_COLOR`, & wire `cargo-nextest`:** Consolidated `pyproject.toml`, retired all
      `# noqa` suppressions via typed JSON/TOML boundary decoders and Win32 `ctypes` `Protocol`s,
      split Python tests into co-located `<stem>_test.py` suites, and added `.config/nextest.toml`.

### Milestone SG-2 — Standalone `100`-Col PR (`SG-2a`), `docs/{style,proofs}`, & `tools/repo_lint` (`SG-2b`..`SG-2d`)

- [x] **`SG-2a` — Land standalone `100`-column / `2`-space formatting PR:** Unified all formatters
      at `100` columns and `2` spaces (`fd7283dfabb45aebd443c93b17400c0ea5e8c804` recorded in
      `.git-blame-ignore-revs`).
- [x] **`SG-2b` — Author `docs/style/01..05_*.md` & `docs/proofs/{math_01,concurrency_01}`, and
      implement `tools/repo_lint` & `tools/py_repo_lint`:** Built isolated `S0` Rust and Python AST
      verifiers, `check-thresholds`, `check-symbols`, `emit-contracts`, `metrics`, and `S0`-backed
      `review-loop` Stage-0 digest extraction, plus `dependency-upkeep`.
- [x] **`SG-2c` — Redesign `S2 <-> S3` Socratic alignment protocol (`socratic-qa`, `single_axis.py`,
      `ask_guard.py`, & `review-loop`):** Centralized pure single-axis modal bounds in
      `single_axis.py`, unified Stage-2 Arbiter `options` packets, and isolated `review-loop` behind
      `host_bridge.py`.
- [x] **`SG-2d` — Generalize repo-agnostic `S0` Declarative Target-DAG & portable monorepo kernel:**
      Split `project.toml` from portable `repo_lint.toml`, compiled reverse-dependency Target-DAG CI
      lanes behind Stage-0 `S0` barriers with `REPO_LINT_BIN` handoff, and enforced
      `project-portability` (`banned_project_identifiers = ["fractal"]`) across portable roots.

### Milestone SG-3 — TypeScript/Contracts Overhaul (`SG-3a`) & Rust/S0/Oracles/Mutants Overhaul (`SG-3b`)

- [x] **`SG-3a` — Migrate TypeScript/CSS to `#private`, symmetric `emit-contracts`,
      `worker/worker_api.ts`, 12-rule `no-unsafe-*`, `WebWorker` `lib`, & `snake_case` stems:**
      Activated Rust -> TS `emit-contracts` (`protocol_api.ts`, `frame_api.ts`) + integer-tagged
      (`0..3`) `worker_api.ts` / `worker_transport.ts`, converted classes to `#private`
      (`ecma: 2022` without `mangle.properties`), isolated `tsconfig.worker.json`, enabled
      `isolatedDeclarations` and all 12 `typescript/no-unsafe-*` rules, wired `AbortController`
      teardown, and brought TS & Python modules into Stepdown compliance.
- [x] **`SG-3b-1` — Harden Rust crates, break `fractals` intra-crate `mod` cycles, extract
      `*_test.rs` siblings, & retire `repo_lint_baseline.json`:**
  - Enabled `.clippy.toml` `HashMap`/`HashSet` bans, Tier-1 `wasm32-unknown-unknown` library Clippy
    checks, `[profile.release] panic = "abort"`, `[profile.release-symbols]`, and cross-arch Tier-2
    `repo_lint check-symbols` (native PE/ELF/Mach-O + unstripped `wasm32` `fractal_engine`).
  - Broke all 4 `fractals` intra-crate `mod` cycles (`fractals/model.rs`, `fractals/simd/lanes.rs`),
    renamed `Palette::get_color` -> `Palette::color`, hardened `server/browser.rs` `PATH` filtering,
    extracted `server/session.rs` (+ `session_test.rs`), added static `Send + Sync`
    (`DirtyTileBatch: Send`) witnesses, enabled `must_use_candidate` +
    `let_underscore_{must_use,drop}` + `unreachable_pub` + `wildcard_enum_match_arm` + `exit` +
    crate-root `print_stdout`/`print_stderr` lints, extracted all `<stem>_test.rs` siblings and
    consolidated `tests/it/main.rs`, enforced 3-tier Public-First + Call-DAG Stepdown and `[Symbol]`
    doc links across `crates/`, and retired `repo_lint_baseline.json`.
- [x] **`SG-3b-1b` — QoL launch/inner-loop workflows, deterministic 3-language & config ordering,
      signature/body invariants, physical `read_file` budgets, & bidirectional `doc-ref:` proof
      parity:**
  - Added `alias run := run-server-release` and `alias run-dev := run-server-dev` with `*args`
    forwarding, `--no-open` support in `tools/launcher/dev.py`, Phase 3 `run-page-{release,dev}`
    aliases in `docs/plans/roadmap.md`, and upgraded `just check-fast` (`oxlint` + native workspace
    `clippy`, deferring `S0` `cargo doc` to `check-s0` / `check`).
  - Enforced `rust-mod-sorted`, `rust-attr-order`, Rust `PrimaryNew` constructor slot, TypeScript
    4-band `public`/`#private` fields + `ts-constructor-first` + `constructor()` stepdown, Python
    `py-constructor-first`, and `config-sorted` across Cargo/Clippy/Oxlint/`repo_lint.toml`/
    `project.toml` `[topology]`.
  - Enforced `no-ambiguous-bool-params`, `rust-split-assert`, and `no-nested-named-fns` across Rust,
    TypeScript, and Python.
  - Enforced `<= 800`-line / `<= 46,080`-byte `file-budget` (splitting `digest.rs` and `arbiter.py`
    along domain seams), `<stem>_test/` multi-file test directories exempt from parent `12`-stem
    caps, non-blocking `> 500`-line `S1` production split radar in `just metrics` and
    `repo_lint digest`, `doc-command-parity` across `AGENTS.md`, `README.md`, `.agents/**`, and
    `docs/proofs/**` (`docs/style/**` joins in `SG-3b-2` once `just check-mutants` lands), canonical
    short `<id>#<slug>` `doc-ref:` grammar, and bidirectional `proof-symbol-parity`.
- [ ] **`SG-3b-2` — Property/stateful-trace suites, `just check-mutants`, `docs/style/**`
      `doc-command-parity` expansion, & `style_roadmap.md` retirement ahead of `Phase 2b`:**
  - Add `proptest >= 1.9` (`default-features = false, features = ["std"]`), `fast-check`, and
    `Hypothesis` algebraic, metamorphic, parser-totality, and stateful-trace oracle suites across
    `crates/`, `fractal-explorer-ui/`, and `tools/`.
  - Add `.cargo/mutants.toml` (`gitignore = true`, principled equivalent-mutant exclusions), wire
    diff-scoped `just check-mutants` locally and as an on-demand `workflow_dispatch` CI audit
    (`fetch_depth = 0`, non-blocking on routine PRs), and document automatic agent Tier-3 trigger
    rules on risky `crates/` logic changes in `AGENTS.md`, `02_testing_and_verification.md`,
    `git-workflow/SKILL.md`, and `.agents/review_overlay.md`.
  - Keep optional brownfield waiver support in `S0` for drop-in portability, migrating its canonical
    format and filename to TOML (`repo_lint_waivers.toml`) and rendering `cfg.general.baseline_path`
    dynamically in `tools/repo_lint/src/metrics.rs`.
  - Expand `doc-command-parity` checked globs in `tools/repo_lint/src/topology/doc_parity.rs` to
    include `docs/style/**` now that `just check-mutants` is live in `justfile`.
  - Finalize governance sync across `AGENTS.md`, `README.md`, `docs/style/01..05`, `.agents/*`, and
    `docs/plans/roadmap.md`, and delete transitional `docs/plans/style_roadmap.md` before entering
    `Phase 2b`.
