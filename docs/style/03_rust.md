# Rust 2024, Mechanical Sympathy, & `unsafe` SIMD Style

This guide specifies Rust 2024 module structure, Public-First Stepdown, error and `#[must_use]`
hygiene, hot-path register rules, and hardware FMA / `unsafe` SIMD invariants across `crates/` and
`tools/repo_lint/`.

> [!NOTE]
> `tools/repo_lint` already conforms to 100% of these rules; `crates/` drains its remaining
> `repo_lint_baseline.json` waivers (`*_test.rs` extraction, `.clippy.toml` `HashMap`/`HashSet` ban,
> `[profile.release] panic = "abort"`, and `[profile.release-symbols]`) in Milestone `SG-3b`.

## 1. Module Layout, Imports, & Formatting

- **Formatting & Zero `mod.rs`:** Format all Rust crates with pinned nightly `rustfmt`
  (`max_width = 100`, `comment_width = 100`, `tab_spaces = 2`), paired with `repo_lint`
  `rust-item-spacing` requiring `1` blank line between functions, `impl`/`trait` blocks, and type
  definitions (allowing compact `use`, `mod`, `const`/`static`, single-line `type`, and body-free
  trait-signature groups). Use modern Rust 2024 `<name>.rs` + `<name>/` module files (`0` `mod.rs`
  files) and keep crate roots to 1-level `pub mod` facades (`pub mod {fractals, render}`).
- **Explicit Intra-Crate `use` Prefixes & Alphabetical `#[derive]`:**
  - Prefix every intra-crate `use` path with `crate::`, `self::`, or `super::` (never bare child
    module names like `use child::Item;`), so external crate imports and internal module imports are
    unambiguous and sorted deterministically by `rustfmt`.
  - Sort `#[derive(...)]` trait lists alphabetically
    (`#[derive(Clone, Copy, Debug, Eq, PartialEq)]`).
- **3-Tier Public-First & Same-Receiver Call-DAG Stepdown:**
  - Order free functions, inherent `impl` methods, and `macro_rules!` kernel templates in 3
    descending visibility tiers: `pub` > `pub(crate)`/`pub(super)` > private (exempting
    `#[cfg(test)]` helper methods at the bottom of `impl` blocks and the tail
    `#[cfg(test)] #[path = "<stem>_test.rs"] mod tests;` mount).
  - Within each tier of a module or inherent `impl` block, place callers above their same-tier,
    same-receiver helpers (`self.*`, `Self::*`), condensing mutual recursion via Tarjan SCCs.
    Lower-tier helpers calling higher-tier `pub` constructors (`Self::new`) never conflict with
    Public-First.
- **Drop-Safe Lifecycle Field Ordering:** Order `struct` fields as
  `Config -> Handles -> Mutable State -> Caches`, strictly preserving explicit-`Drop` guards
  (`InstanceLockGuard`, `ThreadWorker`, `RenderHandle`), implicit RFC-1857 drop-order dependencies
  (`Renderer` must declare `workers` before `receiver` so worker threads join before their channel
  receiver drops), and `#[repr(C)]`/SIMD layouts.

## 2. Types, Errors, Determinism, & `#[must_use]` Hygiene

- **Lexical & Type Idioms:**
  - Prefer named-field struct enum variants over positional multi-field tuple variants whenever
    field roles are not self-evident, mark pure constructors/accessors `const fn`, name conversions
    `as_*` / `to_*` / `into_*` without a `get_` prefix (`Palette::color`, not `get_color`), and use
    lossless `From` widening (`f64::from(u32_val)`) instead of `as` casts where available.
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
    alongside `dbg!`, `todo!`, and `unimplemented!`; assert internal preconditions with split
    single-condition `assert!` or `.expect("lowercase invariant reason")`.
- **Targeted `#[must_use]` & Explicit Discards:**
  - Mark pure getters, constructors, and RAII guards (`InstanceLockGuard`, `DirtyTileBatch`,
    `ConnectionGuard`) `#[must_use]`, backed by `clippy::must_use_candidate`,
    `clippy::let_underscore_must_use`, and `let_underscore_drop` (avoiding noisy `let _ =` discards
    on void-like builders or atomic stores).

  - Use `drop(best_effort_result);` when intentionally discarding a cleanup `Result`, and bind
    `let _unused = must_use_call();` inside `#[should_panic]` tests where `Copy` `#[must_use]`
    return values are evaluated solely to trigger a panic:

    ```rust
    // Good: explicit intent without triggering let_underscore_must_use / let_underscore_drop
    drop(stream.shutdown());
    let _unused = PassMask::try_new(0).expect("zero mask panics in test");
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
    (`doc-ref: math_01_ieee754_and_kernels.md#nan-safe-escape-time-bailout-polarities-and-cycle-detection`):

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
    `repo_lint check-symbols`
    (`doc-ref: math_01_ieee754_and_kernels.md#hardware-fma-quarantine-and-cross-isa-bit-exactness`).
  - **SIMD helper vs. cross-boundary `#[target_feature]`:** Mark small intra-ISA vector helpers
    `#[target_feature(enable = "...")]` + `#[inline]` so LLVM inlines them cleanly into matching
    `#[target_feature]` callers, while **never** putting `#[inline(always)]` on a
    `#[target_feature]` entrypoint called from baseline runtime-dispatch code (which either fails
    compilation or risks leaking target instructions across the CPU-feature check).
- **`#![forbid(unsafe_code)]` & Bulleted `// SAFETY:` Proofs:**
  - Enforce `#![forbid(unsafe_code)]` on `tools/repo_lint` and every `S1` crate/module outside
    `fractals/simd.rs` (and `fractal_wasm` FFI glue), where narrow
    `#[expect(unsafe_code, reason = "...")]` pairs with `undocumented_unsafe_blocks = "warn"` and
    `multiple_unsafe_ops_per_block = "warn"`.

  - Precede every `unsafe` block with a bulleted precondition-by-precondition `// SAFETY:` proof
    naming how each callee invariant is established, maintain `// cSpell:words` headers for SIMD
    intrinsics, and never unwind across `extern "C"` boundaries:

    ```rust
    // SAFETY:
    // - `KernelDispatch::detect` selected `Avx2Fma` after `is_x86_feature_detected!("avx2")`
    //   and `is_x86_feature_detected!("fma")` both returned `true` on this host CPU.
    unsafe { avx2_fma::mandelbrot_4(cx, cy, max_iter, should_interrupt) }
    ```
