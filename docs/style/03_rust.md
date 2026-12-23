# Rust 2024, Mechanical Sympathy, & `unsafe` SIMD Style

This guide specifies Rust 2024 module structure, Public-First Stepdown, error and `#[must_use]`
hygiene, hot-path register rules, and hardware FMA / `unsafe` SIMD invariants across `crates/` and
`tools/tarski/`.

## 1. Module Layout, Imports, & Formatting

- **Formatting & Zero `mod.rs`:** Format all Rust crates with pinned nightly `rustfmt`
  (`max_width = 100`, `comment_width = 100`, `tab_spaces = 2`), paired with `tarski`
  `rust-item-spacing` requiring `1` blank line between functions, `impl`/`trait` blocks, and type
  definitions (allowing compact `use`, `mod`, `const`/`static`, single-line `type`, and body-free
  trait-signature groups). Use modern Rust 2024 `<name>.rs` + `<name>/` module files (`0` `mod.rs`
  files) and keep crate roots to 1-level `pub mod` facades (`pub mod {fractals, render}`).
- **Explicit Intra-Crate `use` Prefixes, Sorted `mod` Bands, & Outer Attribute Order:**
  - Prefix every intra-crate `use` path with `crate::`, `self::`, or `super::` (never bare child
    module names like `use child::Item;`), so external crate imports and internal module imports are
    unambiguous and sorted deterministically by `rustfmt`.
  - Order non-`#[cfg(test)]` `mod` declarations monotonically by `(visibility, mod_name)` (`pub mod`
    -> `pub(crate)`/`pub(super) mod` -> `mod`, alphabetical within each tier; `rust-mod-sorted`).
  - Order outer attributes vertically across all Rust items (`rust-attribute-order`): `///` doc ->
    `#[cfg]` -> `#[repr]` -> `#[derive]` (sorted alphabetically, followed by derive/proc-macro
    helpers such as `#[serde]`) -> `#[must_use]` -> `#[inline]` -> `#[target_feature]` ->
    `#[expect]`, where `#[cfg_attr(pred, inner)]` inherits `inner`'s rank.
- **3-Tier Public-First, `PrimaryNew` `impl` Ordering, & Same-Receiver Call-DAG Stepdown:**
  - Order free functions and inherent `impl` methods in 3 descending visibility tiers: `pub` >
    `pub(crate)`/`pub(super)` > private (exempting `#[cfg(test)]` host seams at the bottom of `impl`
    blocks and the tail `#[cfg(test)] #[path = "<stem>_test.rs"] mod tests;` mount). Pure non-host
    `S1` Functional-Core library crates forbid `#[cfg(test)]` hooks in production `.rs` files
    (`rust-no-library-test-hooks`).
  - Within each visibility tier of an inherent `impl` block, place exact `fn new` first
    (`PrimaryNew`), followed by other `self`-less constructors (`try_new`, `from_*`, `with_*` whose
    return type mentions `Self`, ordered by Call-DAG Stepdown in `OtherConstructor`), above `self`
    methods (`rust-constructor-first`).
  - Within each `(visibility, constructor/method)` sub-tier, place callers above their
    same-sub-tier, same-receiver helpers (`self.*`, `Self::*`), condensing mutual recursion via
    Tarjan SCCs. Methods calling upward into same-tier `Self::new` constructors or lower-tier
    helpers calling higher-tier `pub` constructors never conflict with Stepdown.
  - Ban nested named `fn` declarations inside function or method bodies (`no-nested-named-fns`),
    preserving top-level `const _: () = { const fn assert_send<T: Send>() {} ... };` witnesses.
- **Drop-Safe Lifecycle Field Ordering:** Order `struct` fields as
  `Config -> Handles -> Mutable State -> Caches`, strictly preserving explicit-`Drop` guards
  (`InstanceLockGuard`, `ThreadWorker`, `RenderHandle`), implicit RFC-1857 drop-order dependencies
  (`Renderer` must declare `workers` before `receiver` so worker threads join before their channel
  receiver drops), and `#[repr(C)]`/SIMD layouts.

## 2. Types, Errors, Determinism, & `#[must_use]` Hygiene

- **Scope-Proportional Semantic Compression & Mechanical `[naming]` Hygiene:**
  - Use full canonical words at module, type, field, parameter, and wide-scope boundaries while
    allowing compact algebraic/index symbols (`i`, `j`, `x`, `y`, `c`, `z`) inside tight
    `<= 15`-line loops and math kernels.
  - `tarski.toml` enforces one flat subword tier (`[naming]` `allowed_compounds` +
    `allowed_directories` + `banned_subwords` with `string | string[]` replacement hints) across
    Rust, TypeScript, and Python AST declarations/bindings, directory segments, code file stems, and
    repo-owned non-code filenames (`.md`, `.css`, `.html`, `.svg`, `.yaml`, `.yml`, `.txt`) via
    `identifier-subword` (diagnostic-only with `0` `TextEdit`s), plus
    `filename-reserved-test-segment` (banning `_test`/`_tests` segments inside non-test code
    filenames while keeping leading `test_*` allowed). Root `project.toml` layers monotonic additive
    `[[naming.scoped]]` rules (never removing root bans), banning
    `dir`/`dirs`/`directory`/`directories` -> `direction`/`directions` across I/O-free `S1` math,
    engine, state, Wasm, and UI trees while allowing canonical Rust `dir`/`dirs` and full
    `directory`/`directories` for filesystem paths at root.
  - Ban genuinely ambiguous/cryptic truncations and split-brain twins (`config` over `cfg`, `temp`
    over `tmp`, `context`, `error`, `message`, `buffer`, `source`, `destination`, `previous`,
    `current`, `signature`, `governance`, `pattern`, `object`, `definition`, `process`, `column`,
    `address`, etc.) without banning full English words (`configuration`, `temporary`, `directory`),
    real English/web homographs (`dim`, `snap`, `lit`, `rem`), or universal host-language idioms
    (`dir`/`dirs`, `doc`/`docs` for documentation vs. `document`/`documents` for parsed files, `seq`
    vs. `sequence`, `cap` vs. `capacity`, `len` vs. `length`, `cwd`, Python `dict`). Prefer accurate
    domain morphology in `tools/dictionaries/*.txt` over synonym dodging (`.cspell.json` enforces
    English/domain orthography at `minWordLength: 3` with `0x[0-9a-fA-F_]+` hex-literal ignoring
    only—zero code-abbreviation `flagWords`).
- **Lexical & Type Idioms:**
  - Prefer named-field struct enum variants over positional multi-field tuple variants whenever
    field roles are not self-evident, ban `>= 2` positional `bool` parameters on `pub` /
    `pub(crate)` signatures (`no-ambiguous-bool-params`), mark pure constructors/accessors
    `const fn`, name conversions `as_*` / `to_*` / `into_*` without a `get_` prefix
    (`Palette::color`, not `get_color`), and use lossless `From` widening (`f64::from(u32_val)`)
    instead of `as` casts where available.
  - Keep visibility narrow (`unreachable_pub = "warn"` with `redundant_pub_crate = "allow"` on
    crate-internal facades) and add compile-time `Send + Sync` witnesses on shared core types
    (`Send` on `!Sync` `DirtyTileBatch`).
  - Use `BTreeMap` / `BTreeSet` or sorted `Vec` for deterministic iteration;
    `std::collections::{HashMap, HashSet}` are banned via `.clippy.toml` `[[disallowed-types]]`.
- **Zero-Dependency Error Enums, Secret Hygiene, & Library Purity:**
  - Model recoverable `S1` boundary errors (`wire.rs` `TryFrom`, CLI/auth/instance checks) as
    zero-dependency enums implementing `fmt::Display` and `std::error::Error`—never
    `Result<T, String>`.
  - Implement custom `fmt::Debug` redacting secret-bearing fields as `"<redacted>"` (`ServerAuth`),
    use checked arithmetic (`checked_mul`, `checked_add`) on untrusted wire/file decoders, ban
    `std::process::exit` workspace-wide (`clippy::exit`), and enforce
    `#![warn(clippy::print_stdout, clippy::print_stderr)]` on library crates (`fractal_core`,
    `fractal_engine`, `fractal_state`).
  - Ban `.unwrap()` across all production targets (`allow-unwrap-in-tests = true` in `.clippy.toml`
    permits `.unwrap()` inside `#[cfg(test)]` and `tests/**` without filler `.expect()` ceremony),
    alongside `dbg!`, `todo!`, and `unimplemented!`; assert internal preconditions with `assert!` or
    `.expect("lowercase invariant reason")`.
- **Targeted `#[must_use]` & Explicit Discards:**
  - Mark pure getters, constructors, and every production `Drop` type (`InstanceLockGuard`,
    `DirtyTileBatch`, `TaskContext`, `ConnectionGuard`, `RenderHandle`, `ThreadWorker`)
    `#[must_use]` (`rust-drop-must-use`), backed by `clippy::must_use_candidate`,
    `clippy::return_self_not_must_use`, `clippy::let_underscore_must_use`, and `let_underscore_drop`
    (avoiding noisy `let _ =` discards on void-like builders or atomic stores).

  - Use `drop(best_effort_result);` when intentionally discarding a cleanup `Result`, and wrap
    `Copy` `#[must_use]` calls inside `std::hint::black_box(...)` in `#[should_panic]` tests where
    return values are evaluated solely to trigger a panic:

    ```rust
    // Good: explicit intent without triggering let_underscore_must_use / dropping_copy_types
    drop(stream.shutdown());
    std::hint::black_box(CartesianSpace::new(Size::new(0, 10), bounds));
    ```

  - Set `[profile.release] panic = "abort"` (eliminating unwinding tables on hot loops) and
    `[profile.release-symbols]` (`inherits = "release"`, `strip = "none"`) for symbol verification.

## 3. Hot Kernels, Hardware FMA Quarantine, & `unsafe` SIMD

- **Register-Pure, Division-Free Inner Loops:**
  - Precompute reciprocals (`1.0 / f64::from(samples)`), JSON/wire validation, and heap allocations
    in the control plane. Keep escape-time inner loops purely in registers `(x, y, x_sq, y_sq)`,
    compute `2xy` as `(x + x) * y`, hoist row-invariant `cy`, average power-of-two supersamples via
    bit shifts, pack pixels via `u32::from_le_bytes([r, g, b, 255])`, and index `Arc<Palette>` in
    `O(1)`.

  - **Both `NaN`-safe bailout polarities:** Always place `<` inside a positive ordered comparison so
    `NaN` evaluates to `false` and terminates immediately
    (`proof-ref: math_01#nan-safe-bailout-polarities-and-cycle-detection`):

    ```rust
    // Continuation polarity (plain integer escape-time loop):
    while x_sq + y_sq < 4.0 && iter < max_iter { ... }

    // Early-exit polarity (multi-stage smooth / derivative loop):
    if !(norm_sq < bailout_sq) {
      break;
    }
    ```

    _Anti-pattern:_ `if norm_sq >= bailout_sq { break; }` loops forever when `norm_sq` becomes
    `NaN`.
- **Hardware FMA Quarantine & `#[target_feature]` Inlining Rules:**
  - `f64::mul_add` and `f32::mul_add` are banned workspace-wide in `.clippy.toml` because unguarded
    `mul_add` emits software `libm::fma` function calls on baseline `x86-64-v1` and
    `wasm32-unknown-unknown`.
  - Enable `#[expect(clippy::disallowed_methods, reason = "...")]` **only** inside functions gated
    by `#[target_feature(enable = "avx2,fma")]` (`x86_64`) or `#[target_feature(enable = "neon")]`
    (`aarch64`), verified across native PE/ELF/Mach-O and unstripped `wasm32` release builds by
    `tarski check-symbols`
    (`proof-ref: math_01#hardware-fma-quarantine-and-cross-isa-bit-exactness`).
  - **SIMD helper vs. cross-boundary `#[target_feature]` (`rust-target-feature-inline`):** Mark
    private intra-ISA vector helpers `#[target_feature(enable = "...")]` + `#[inline]` so LLVM
    inlines them cleanly into matching `#[target_feature]` callers, while **never** putting
    `#[inline]` or `#[inline(always)]` on a non-private `#[target_feature]` entrypoint called from
    baseline runtime-dispatch code.
- **`#![forbid(unsafe_code)]` & Bulleted `// SAFETY:` Proofs:**
  - Enforce `#![forbid(unsafe_code)]` on `tools/tarski` and every `S1` crate/module outside
    `fractals/simd.rs` (and `fractal_wasm` FFI glue), where narrow
    `#[expect(unsafe_code, reason = "...")]` pairs with `undocumented_unsafe_blocks = "warn"` and
    `multiple_unsafe_ops_per_block = "warn"`.

  - Precede every `unsafe` block with a bulleted precondition-by-precondition `// SAFETY:` proof
    naming how each callee invariant is established, maintain `// cSpell:words` headers for SIMD
    intrinsics, never unwind across `extern "C"` boundaries, and export Wasm FFI entrypoints with
    `#[unsafe(export_name = "strictCamelCase")]` so TypeScript Wasm export interfaces stay aligned
    with `ts-identifier-case` without suppressions:

    ```rust
    // SAFETY:
    // - `KernelDispatch::detect` selected `Avx2Fma` after `is_x86_feature_detected!("avx2")`
    //   and `is_x86_feature_detected!("fma")` both returned `true` on this host CPU.
    unsafe { avx2_fma::mandelbrot_4(cx, cy, max_iter, should_interrupt) }
    ```
