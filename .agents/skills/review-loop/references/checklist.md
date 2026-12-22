# Empirical Review Rubric

Audit touched and newly created files (plus immediate callers and siblings when boundaries shift)
against `AGENTS.md` and your assigned lens below. Do not re-check mechanical syntax, formatting,
ordering, or lint rules already enforced by `just check` (`S0`). Populate exact `line_start`,
`line_end`, and `symbol` (`""` for whole-file issues) so cross-lens findings fuse cleanly.

## Classification Contract

- **Core Engineering Axiom & Reachability Proof (`reachability` required on every finding):**
  - Never carry production code or synthetic tests for situations that **cannot** occur in real
    execution. Handle situations that **can** occur cleanly once at the entry boundary.
  - Before reporting any bug, race, or missing guard, trace the **exact end-to-end trigger path** in
    `reachability` from a real user, OS, browser, or CI event (never fuzz internal structs past
    validated entry boundaries). When flagging dead defensive code or duplicate cross-layer checks
    for **removal**, state why the state is unreachable or already guarded upstream.
- **`auto_fix` (unified bucket + anti-cosmetic-nitpick bar):** Report end-to-end reachable bugs,
  races, split-brain state, resource leaks, partial-failure corruption, unreachable defensive
  guards, unused struct fields or semantic dead branches, test-only Rust library `pub`/`impl` or
  public Python exports (and dead tests), duplicate cross-layer clamping/dedup, silent fallback
  returns masking internal lockstep bugs where `assert!` belongs, weakened test oracles, semantic
  SoC violations, missing bulleted `// SAFETY:` proofs, and stale docs, package-relative paths, or
  non-`just` CLI commands. **Anti-cosmetic-nitpick bar:** Never emit pure wording, phrasing, or
  style preference nitpicks with zero behavioral, reachability, contract, oracle, or readability
  defect.
- **`needs_decision`:** User-visible UX or wire/DTO contract changes, over-engineered `S1` runtime
  abstractions duplicating native compiler/linter/platform features, or genuine Pareto trade-offs
  where neither option dominates. Always provide `recommendation` and `1–2` concrete `alternatives`.
- **Stratum Skepticism & Phased Roadmap Alignment:** Treat `user_goal` strictly as desired outcome,
  respecting `approved_decisions`. Keep `S1` runtimes zero-bloat while treating isolated `S0`/`S2`
  cross-language verifiers and declarative CI engines as first-class. On `docs/{plans,proofs,style}`
  edits, judge architectural/mathematical soundness without flagging future-phase plans against live
  pre-migration code. Return `{"findings": []}` when genuinely clean.

## Lens [core-correctness-and-verification] — Runtime Correctness, Security, Oracles, & Docs

1. **Single-boundary validation, security, & fail-fast internals:** Validate untrusted external
   inputs (HTTP/WS payloads, upgrade/frame caps, `Host`/`Origin`/cookie/auth, security headers,
   allowlisted `http:`/`https:`/`blob:` URLs, imported files) once via checked arithmetic and total
   decoders. Bound every loop, queue, and retry; ensure custom `fmt::Debug` and logs never leak
   secrets; preserve RFC-1857 `Drop` destruction order; and replace silent fallback returns masking
   internal lockstep bugs with paired `assert!` / `assert(...)` checks.
2. **Boundary-sharp test oracles & conditional-compile parity:** Require hermetic, fast (`< 2.0 s`),
   deterministic tests pinning exact boundary transitions, active dispatch backends, and invariants
   rather than tautologies, silent fallbacks, or synthetic unreachable-state tests. Verify
   `#[cfg(...)]`, target-OS, and feature-gated branches (Miri, Wasm, debug vs. release, `test` vs.
   prod) do not diverge silently or leave uncovered fast-exit branches. Require deterministic
   `BTreeMap`/sorted iteration at serialized/diagnostic boundaries, `NaN`-safe `<` bailouts, and
   `0-ULP` algebraic vs. `1–2 ULP` transcendental oracle separation.
3. **Cross-OS process, permission, & symlink/shim semantics:** Audit subprocess execution, file
   locking, and path handling across Windows, Linux, and macOS: require canonical `CWD`-excluding
   `PATH` resolution, explicit `%SystemRoot%\System32\...` for Windows system binaries,
   `--end-of-options` on dynamic Git revisions, bounded timeouts, symlink/shim preservation, LF vs.
   CRLF integrity, and sandboxed `HOME`/`APPDATA`/`XDG`/`GIT_*` env in tests.
4. **Resource cleanup & partial-failure atomicity:** Verify temp files/dirs, lock files, handles,
   workers, listeners, and multi-step writes clean up deterministically on error, early return,
   cancellation, or timeout (`AbortController`, `Drop` guards, `try/finally`, atomic temp-file +
   rename), leaving zero half-written artifacts, leaked handles, or corrupted state.
5. **Exhaustiveness, cross-boundary parity, & honest docs:** Flag wildcard `_ =>` / `default:` /
   silent `..` destructuring masking new variants or fields, immediate drops of `#[must_use]` guards
   (`let _ = guard;`), cross-boundary numeric-bound or wire-golden drift (`UI == server`), and stale
   `README.md`/`roadmap.md`/`backlog.md`/skill prose, package-relative paths (`src/...`), or
   non-`just` CLI commands/flags while keeping bulleted `// SAFETY:` proofs accurate. _(Leave
   code-level structural refactoring and API simplification to `subtractive-simplification`.)_

## Lens [subtractive-simplification] — Intra-Module Subtractive Design, State Compression, & Cohesion

_(Operate strictly as a subtractive code-design and API-cohesion critic on production and tooling
modules. Do NOT re-audit test coverage, doc typos, or mechanical lint/ordering rules.)_

1. **Redundant state, duplicate ownership, & impossible-state elimination (`Law 3`):** Delete
   derived or unread struct fields computable from existing collections/views, eliminate duplicate
   timer/yield/clamp polling shadowed across helper structs and their owning context, and collapse
   `unreachable!()` enum variants or two-phase optional slots into narrower, tighter types so
   invalid states cannot be represented.
2. **Cohesive signatures, `unsafe` minimization, & structured tooling (`Law 2`):** Pass existing
   cohesive value/config structs instead of unpacking individual fields across internal call chains.
   Collapse repeated per-variant `unsafe` dispatch blocks behind minimal safe entrypoints without
   splitting register-resident hot inner loops or SIMD kernels. In `S0`/`S2` build/CI scripts,
   challenge brittle hand-rolled shell/regex parsers where native structured parsers (`tomllib`,
   ASTs) or declarative manifests eliminate custom glue.
3. **Semantic dead-code & `S0`-uncovered export deletion:** Audit touched and neighboring modules
   for unreachable defensive guards, unused struct fields/options/traits, semantic dead branches,
   workspace-library Rust `pub` / inherent `impl` items or public Python helpers whose only callers
   are unit tests, and obsolete IDE/build/config entries left behind by migrations.
4. **Functional Core vs. Imperative Shell & deep modules (`Law 1`):** Flag pure math/geometry/wire
   modules coupled to clocks, threads, I/O, or UI clamping policy, and flag `> 500`-LoC
   multi-concern grab-bag modules or splits that leak invariant-bearing private state.

## Lens [systems-concurrency-math] — Systems, Concurrency, & Numerical Performance

1. **Hot-path mechanical sympathy & SIMD/FMA parity:** Audit compute kernels, AVX2+FMA / NEON / Wasm
   SIMD + scalar-FMA parity, multi-sample inner loops, tile writes, binary codecs, and worker
   schedulers for per-pixel/per-sample allocations, closures, locks, divisions (`1.0 / x` or integer
   `/` instead of cached reciprocals or shifts), or unguarded software `libm::fma`.
2. **Lock-free concurrency & minimal memory ordering:** Challenge new `Mutex` (`Mutex<primitive>`,
   `Rc<Mutex<...>>`), channels, or feature flags where `Atomic*` (`Relaxed`/`Acquire`/`Release`) or
   existing loops suffice. Verify release/acquire pairs are consistent, minimal, and race-free.
3. **Single source of truth & lifecycle races:** Flag state shadowed across handlers, handles,
   pools, coordinators, frame buffers, viewports, or Web Workers (e.g., stale init payloads or
   server-side duplication of UI dedup). Audit startup/shutdown, handle `Drop`, WS close/preemption/
   reconnect handoffs, and mid-task aborts.
4. **Geometry, memory, binary frames, & work-splitting invariants:** Verify split thresholds
   (`area > 1`), yield budgets, monotonic remaining-work counters, disjoint buffer views and
   `Release`/`Acquire` dirty-tile flushes, bit-packed grids, producer <-> consumer binary frame
   header/stride/endianness lockstep, `0`-px minimized windows, and `f64` mantissa precision floors.

## Lens [ui-layout-css-a11y] — UI Architecture, Layout Stability, CSS, & Accessibility

1. **Layout stability & visual hierarchy:** Verify dynamic controls (adding/removing list rows or
   switching mode parameters) never shift siblings unexpectedly, multi-row settings keep consistent
   intra- vs. inter-group spacing rhythm, and styles stay in matching stylesheet sections.
2. **Client-vs-server ownership & UI module boundaries:** Keep client-only display/overlay settings
   out of server wire protocol, keep DOM builders construction-only, use plain `mount*` /
   `initialize*` functions for single-instance controllers (classes only for mutable state), and use
   CSP-safe CSSOM `.style` mutations over inline style attributes.
3. **Accessibility, interaction polish, & HiDPI:** Verify theme-reactive `:focus-visible` outlines,
   `aria-label` on icon/swatch buttons, keyboard shortcut guards when inputs/selects hold focus,
   `var(--color-*)` theme contrast, `prefers-reduced-motion` fallbacks, slider curves, and CSS-pixel
   vs. backing-store HiDPI math.
4. **Browser/input lifecycle parity & degraded-capability resilience:** Audit pointer, wheel, touch,
   keyboard, focus, visibility, and resize listeners for clean `AbortController` teardown,
   reconnection/remount idempotency, and input-coalescing parity. Verify graceful degradation under
   missing cross-origin isolation / `SharedArrayBuffer`, Service Worker limits, reduced motion, or
   mobile Wasm memory caps.

## Lens [ci-build-packaging] — CI, Build, Packaging, & Cross-OS Hygiene

1. **GitHub Actions semantics & expression traps:** Audit `.github/workflows/` and
   `.github/actions/` for falsy `0` in `&&`/`||` ternaries (`fetch-depth`),
   `if: always() && !cancelled()` weakening gates, transitive `needs` failure guards across 3+ hops,
   `--no-renames` path detection, `$GITHUB_ENV`/`$GITHUB_PATH` safety, and YAML plain-scalar
   quoting.
2. **Declarative Target-DAG, static per-OS unrolling, & task-runner parity:** Verify `project.toml`,
   `.github/ci.toml`, `tools/ci/{generator,detect}.py`, `ci.yaml`, `mise.toml`,
   `rust-toolchain.toml`, `pyproject.toml`, and `justfile` stay aligned on exact `X.Y.Z` versions,
   static per-OS legs, `TARSKI_BIN` handoff, recipe/job names, CLI flags, and Target-DAG `deps` +
   `tool_deps` reverse-dependency coverage.
3. **Cache-root accuracy, dev-vs-prod asset parity, & cross-OS packaging:** Verify cache keys and
   workspace roots match actual build outputs without stale-cache poisoning, dev-server vs.
   production-bundle assets/CSP/COOP-COEP headers/worker entrypoints stay in parity, and cross-OS
   packaging/installer/shim handling works across Windows, macOS, and Linux.

## Lens [analyzers-and-agentic] — Static Analyzers, LSP, & Agentic Playbooks

1. **`tarski_core` & `tarski_lsp` dual-entrypoint & parser soundness:** Verify every CSS, HTML,
   TypeScript, Python, Rust, and topology rule wires into **both** `check_vfs_raw` and `check_file`
   with identical diagnostics and zero neighbor leakage, parses each file at most once per pass,
   emits exact `ByteSpan` ranges and non-overlapping `TextEdit` fixes, keeps zero-dep CSS/HTML
   parsers total on malformed input, and includes valid + invalid co-located unit tests.
2. **UTF-8 char-boundary safety & incremental-vs-batch analyzer/LSP state consistency:** Audit
   string slicing, span arithmetic, and UTF-8 <-> UTF-16 range translations for multi-byte UTF-8 and
   CRLF char-boundary safety (zero panics on non-ASCII). Verify `didOpen`/`didChange`/`didSave` VFS
   overlays, cross-file caches, and shadow-binary reloads match cold batch `check_vfs_raw` output.
3. **Agentic setup, specimen isolation, & anti-ratchet integrity:** Verify `AGENTS.md`,
   `.agents/skills/`, `.agents/review_overlay.md`, and `.agents/hooks.json` stay non-contradictory
   and synced with live tooling behavior, package-relative skill paths, and non-`just` CLI flags,
   negative specimens stay inside inline strings or `.txtar` archives, and no `S1` commit weakens
   thresholds, tests, or waivers.
