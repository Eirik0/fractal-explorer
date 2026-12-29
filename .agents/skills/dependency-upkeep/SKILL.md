---
name: dependency-upkeep
description: >-
  On-demand polyglot dependency and toolchain upgrades enforcing a >= 7-day release-age cooldown,
  strict Stratum S0 vs. S1 PR separation, exact X.Y.Z 4-way mise/CI/release semver sync, 4-OS
  channel-rust-nightly.toml component verification, and .clippy.toml <-> deny.toml duplicate sync.
  Use whenever upgrading Rust crates, npm packages, Python uv.lock tools, mise/Rust toolchains, or
  GitHub Actions SHAs.
---

# Polyglot Dependency & Toolchain Upkeep

This repository avoids noisy automated dependency-bot PR floods in favor of deliberate, verified,
on-demand upkeep sweeps governed by strict supply-chain cooldowns and stratum separation.

## 1. Release-Age Cooldown (`>= 7` Days) & Stratum Separation

- **`>= 7`-Day Release-Age Cooldown:** Never upgrade a crate, npm package, Python package, host
  binary, or GitHub Action to a version published fewer than **7 full days** ago
  (`published_at <= now - 7d`), giving ecosystems time to yank compromised releases or regressions.
  - _Security exception:_ Active vulnerability advisories flagged by `cargo-deny check advisories`,
    `npm audit`, or GitHub Security Advisories bypass the 7-day wait once the patched upstream
    release is verified clean.
- **Strict Stratum `S0` vs. `S1` PR Separation:** Never mix `S0` verifier/tooling bumps and `S1`
  shipping runtime dependency bumps in the same PR:
  1. **Stratum `S0` Tooling & Verifier PRs:** `mise.toml` + `mise.lock`, `rust-toolchain.toml`,
     `RUST_NIGHTLY_TOOLCHAIN`, `.github/ci.toml` / `.github/workflows/*.yaml` Action SHAs,
     `pyproject.toml` + `uv.lock`, `tools/tarski/Cargo.toml` + `tools/tarski/Cargo.lock`, and
     dev-only root `package.json` + `package-lock.json` (keeping every `zero_dep_npm_packages`
     frontend `package.json` in `project.toml` at `0` dependencies).
  2. **Stratum `S1` Shipping Runtime PRs:** Root `Cargo.toml` (`[workspace.dependencies]`) + root
     `Cargo.lock`, preserving the per-crate dependency allowlists declared under
     `[topology.s1_crate_allowed_deps]` and `[topology].zero_dep_npm_packages` in `project.toml`
     (zero dependencies on pure foundation crates, zero I/O/`serde`/`tokio` on pure compute crates,
     zero `tokio`/`axum` on pure DTO crates, and zero runtime npm `"dependencies"` on UI packages).

## 2. Exact `X.Y.Z` 4-Way Toolchain Synchronization

Host tools use exact `X.Y.Z` semver pins (never floating `"stable"`, `"latest"`, or `"3.15"`).
Whenever upgrading `node`, `python`, `uv`, `just`, `cargo-deny`, `cargo-nextest`, or stable Rust,
update all four surfaces in lockstep in a single commit (`tarski` `toolchain-parity` checks
`mise.toml`, `rust-toolchain.toml`, `.github/ci.toml`, and `release.yaml`, while
`tools/ci/config_test/parity_test.py` additionally checks `mise.lock`, installed tools, and
`cache-warm.yaml`):

1. **`mise.toml` & 4-OS `mise.lock`:** Update the exact `X.Y.Z` version in `mise.toml` and run
   `mise lock` so SHA-256 digests refresh across `linux-x64`, `linux-arm64`, `macos-arm64`, and
   `windows-x64` (`cargo-mutants` stays out of `mise.toml` because upstream omits `linux-arm64` and
   `macos-arm64` binaries; its exact `X.Y.Z` pin lives in `.github/ci.toml`
   `[toolchains.cargo-mutants]` via `taiki-e/install-action` for Linux-only PR CI and is enforced by
   `tools/ci/config_test/parity_test.py` plus local `cargo-mutants --version` parity in
   `tools/tasks/mutants.py` (install locally via
   `cargo install --locked cargo-mutants --version <pinned>`).
2. **`rust-toolchain.toml`:** Update `channel = "X.Y.Z"` (keeping `components = ["clippy"]` and
   `targets = ["wasm32-unknown-unknown"]`). `tools/ci/config.py` reads `rust-toolchain.toml` via
   standard-library `tomllib` and projects `RUST_STABLE_TOOLCHAIN` (plus explicit `components` and
   `targets`) into generated `.github/workflows/ci.yaml` and `.github/workflows/cache-warm.yaml`
   when you run `just fix`; `.github/actions/setup-rust/action.yaml` requires an explicit
   `toolchain` input.
3. **`.github/ci.toml` (+ `just fix`):** Update matching `[toolchains.*.with]` versions (`node`,
   `python`, `uv`, `just`, `cargo-deny`, `cargo-nextest`), `PLAYWRIGHT_VERSION` whenever bumping
   `playwright-core` in root `package.json` / `package-lock.json` (enforced by
   `tools/ci/config_test/parity_test.py`), and full 40-char Action commit SHAs with
   `comment = "vX.Y.Z"` (keeping `taiki-e/install-action >= v2.90.19` for Windows `7z` `.zip`
   fallback), then run `just fix` to recompile `.github/workflows/ci.yaml` and
   `.github/workflows/cache-warm.yaml`.
4. **`.github/workflows/release.yaml` (and
   `.github/actions/setup-{tarski,playwright}/action.yaml`):** Update `NODE_VERSION`,
   `PYTHON_VERSION`, `RUST_NIGHTLY_TOOLCHAIN`, `RUST_STABLE_TOOLCHAIN` (matching
   `rust-toolchain.toml`, enforced by `tarski` `toolchain-parity`), and any Action 40-char commit
   SHAs + `# vX.Y.Z` comments to match `.github/ci.toml` identically (`actions/cache/{restore,save}`
   SHAs in `setup-tarski/action.yaml` and `setup-playwright/action.yaml` must stay aligned with
   `[toolchains.cache-*]` in `.github/ci.toml`, enforced by `tools/ci/config_test/parity_test.py`).

## 3. Pinned `RUST_NIGHTLY_TOOLCHAIN` (`rustfmt` + `miri` + Wasm `-Z build-std`) Verification

Before bumping `nightly-YYYY-MM-DD` (used strictly for nightly `rustfmt` formatting, Tier-2
`cargo miri test`, and `-Z build-std` Wasm builds):

1. Fetch `https://static.rust-lang.org/dist/YYYY-MM-DD/channel-rust-nightly.toml` (`>= 7` days old)
   and verify that **both** `[pkg.rustfmt-preview]` (or `rustfmt` rename target) and
   `[pkg.miri-preview]` report `available = true` across all 4 host triples:
   - `x86_64-unknown-linux-gnu`
   - `aarch64-unknown-linux-gnu`
   - `aarch64-apple-darwin`
   - `x86_64-pc-windows-msvc`
2. Update the exact `nightly-YYYY-MM-DD` string in lockstep across:
   - `.github/ci.toml` (`RUST_NIGHTLY_TOOLCHAIN` driving `rust-fmt`, `rust-miri`, `rust-wasm`, and
     compiled `cache-warm.yaml`, plus hardcoded `+nightly-YYYY-MM-DD` `run` commands),
   - `.github/workflows/release.yaml` (`RUST_NIGHTLY_TOOLCHAIN`),
   - `justfile` (`+nightly-YYYY-MM-DD` on `fmt` and `miri` commands), and
   - `.vscode/settings.json` (`"rust-analyzer.rustfmt.extraArgs": ["+nightly-YYYY-MM-DD"]`).
3. Run `just fix` and `just check-deep` locally to confirm zero formatter churn or Miri breakage.

## 4. Dual-Lockfile `cargo-deny` & `.clippy.toml` Duplicate Sync

- **Root `S1` Workspace (`Cargo.lock` + `deny.toml` + `.clippy.toml`):**
  - Root `deny.toml` enforces `multiple-versions = "deny"`. After running `cargo update` on `S1`,
    prune any newly resolved duplicate transitive crates first (`cargo tree -d`).
  - Keep every remaining unavoidable upstream transitive duplicate synchronized **1:1** between
    `.clippy.toml` `allowed-duplicate-crates` (sorted crate names) and root `deny.toml`
    `[bans].skip` (`{ crate = "<name>@<lower-version>", reason = "..." }`), then verify with
    `cargo-deny --locked check`.
- **Isolated `S0` Verifier (`tools/tarski/Cargo.lock` + `tools/tarski/deny.toml`):**
  - `tools/tarski` enforces `100%` `crates.io` registry sources and permissive licenses under
    `multiple-versions = "allow"` so AST parser upgrades never pollute `S1`'s lockfile. Verify via
    `cargo-deny --manifest-path tools/tarski/Cargo.toml --locked check`.

## 5. Verification Checklist

1. Refresh lockfiles cleanly: `just install` (`npm ci`, `uv sync --locked`, `cargo-deny fetch db`,
   `cargo fetch --locked` on both root `Cargo.toml` and `tools/tarski/Cargo.toml`).
2. Regenerate workflows and formatters: `just fix`.
3. Run full Tier-1 and Tier-2 verification: `just check` (plus `just check-deep` whenever Rust
   toolchains, `Cargo.lock`, or `RUST_NIGHTLY_TOOLCHAIN` changed, and `just check-deep-browser` or
   `just check-deep` whenever `playwright-core` / `PLAYWRIGHT_VERSION` or E2E browser/bundler
   devDependencies in `package-lock.json` changed).
