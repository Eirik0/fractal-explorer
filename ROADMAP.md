# Roadmap

Planned engineering upgrades and product milestones for `fractal-explorer`, ordered in **recommended implementation sequence**
so each phase establishes the foundation needed by downstream work with minimal rework. Every phase upholds the repository's
core principles: mechanical sympathy on hot paths, zero unnecessary dependencies, strict unidirectional layering, and always-on
deterministic verification.

---

## Phase 1 — Live Bug Fixes, Build Hygiene, Localhost Security, & Automated Releases

Eliminate live numerical, concurrency, bundler, and localhost-security hazards first, then lock down workspace hygiene,
standalone desktop usability, and serialized multi-OS binary releases before splitting crates.

- [x] **Critical live numerical, concurrency, & production-bundler fixes:**
  - Fix `CartesianSpace` precision invariants: enforce a **per-pixel** mantissa ULP floor
    (`scale_inv >= K * max(|origin|, |end|) * f64::EPSILON`) **and** `scale_inv >= f64::MIN_POSITIVE` (eliminating both
    `(0, 0)` deep-zoom resize bricking where `min_scale == 0.0` and ~11 octaves of macro-block/anchor-pinning artifacts), guard
    extreme zoom-out overflow to `+Infinity`/`NaN`, and replace non-reversible linear wheel zoom (`1.0 - factor`) with
    homomorphic exponential scaling (`(-clamped_factor).exp()`).
  - Align `mandelbrot::escape_time` (`z_0 = 0`) with `julia::escape_time` so escape counts match across native kernels, smooth
    coloring, perturbation, and custom formulas; round power-of-two supersample channel shifts
    (`(sum + (1 << (shift - 1))) >> shift`); coalesce intermediate `SetSize` bursts during `Renderer::drain_and_finish`;
    replace per-pixel atomic RMW `fetch_sub` on single-writer `TaskControl::samples_remaining` with a worker-local counter and
    periodic `Ordering::Relaxed` `store`; remove redundant software-`fma` `mul_add` calls on exact dyadic subsample grids
    (configuring `clippy::suboptimal_flops` cleanly); poll `interrupt_flag` every ~`4,096` inner-loop iterations on
    high-iteration renders; and close the `is_active_client` stale-session race in `main.rs`.
  - Remove production-only Terser hazards in `vite.config.ts` (`booleans_as_integers: true`, which serializes `bool`s as
    `1`/`0` and breaks `serde_json`, plus `unsafe_math: true`), add an explicit runtime guard alongside `assert(!initialized)`
    in `main.ts`, prevent Android Chrome virtual-keyboard canvas resizes (`interactive-widget=resizes-visual` and `>= 16px`
    mobile input font size to stop iOS auto-zoom), and add a Terser production-bundle smoke test plus
    `ClientMessage <-> serde_json` golden round-trip tests in `make check`.
- [x] **Workspace ignores, linter self-coverage, & supply-chain/CI hardening:**
  - Rely on native `.gitignore` traversal and narrow `include` roots across CLI tools while retaining `package-lock.json` in
    `.oxfmtrc.json` and `target/` in `.stylelintrc.json`, paired with a `.gitignore` <-> `.htmlvalidateignore` parity check.
  - Exempt ESTree AST-visitor map keys in `tools/linters/oxlint/identifier-case.rule.ts` so `project/identifier-case` applies
    across `tools/linters/**/*.ts`, extend `project/mangling-underscore` to guard untyped object-literal FFI/storage hazards,
    flip `.oxlintrc.json` `considerDefaultExhaustiveForUnions` to `false` so bare `default:` branches cannot mask new union
    variants, add `knip` dead-export/unused-dependency checks (recommending the official `knip` and `zizmor` VS Code extensions
    in `.vscode/extensions.json` alongside `github.vscode-github-actions`), and allow component-scoped DOM builder modules
    (`*.dom.ts` alongside `ui.utils.ts` in cohesive subdirectories within the `4..9` file cap).
  - Default local `make` invocations to concise output (`make check VERBOSE=1` opt-in locally; verbose in GitHub Actions via
    `CI=true`), updating `tools/ci/test_ci.py` to evaluate Make conditionals, `review_loop/rubric.py` to match workspace globs,
    and `tools/ci/agents_md.py` to enforce the `15,000`-byte `AGENTS.md` budget.
  - Pin GitHub Actions to 40-char commit SHAs with explicit `permissions: { contents: read }`, lint workflows and composite
    actions via `zizmor` (`--offline` in `.venv`) paired with structural workflow invariants in `tools/ci/test_ci.py`, gate
    Rust security advisories, `MIT`-compatible licenses, and banned crates via `cargo-deny` in both local `make check`
    (bootstrapped into gitignored `.cargo-tools/` by `make install` with offline-safe local checks) and CI, add `--locked`
    across Cargo `Makefile`/CI commands (`npm ci` in `Makefile`), and pin a shared `nightly-YYYY-MM-DD` for `rustfmt` (reused
    by Phase 2 `Miri` and Phase 3 `-Z build-std`).
- [x] **Localhost security & fallible wire validation (cross-site WebSocket hijacking, DNS rebinding, & DoS protection):**
  - Generate a 256-bit launch capability token via `getrandom` (already in `Cargo.lock`), bootstrap it via a one-time `/launch`
    redirect setting a port-scoped `HttpOnly; SameSite=Strict` cookie or `<meta>` tag (never leaving `?token=` in the visible
    URL bar where `#...` share links copy it), and validate **both** `Host == 127.0.0.1:<port>` and
    `Origin == http://127.0.0.1:<port>` plus token on WebSocket upgrade (gating Vite's dev proxy via
    `Origin == http://127.0.0.1:5173` and an env-passed dev token, disabled in release).
  - Set **both** `.max_frame_size(256 KiB)` and `.max_message_size(256 KiB)` (plus bounded write buffers) on
    `WebSocketUpgrade`, enforce fallible `TryFrom` wire bounds (`1 <= width, height <= 16_384` with max pixel area,
    `1 <= ColorStep.steps <= 4_096` with `palette.len() <= 256`, `PassMask::try_new`, `1 <= max_iterations <= MAX_ITER`), and
    serve strict `Content-Security-Policy`
    (`default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'`, forbidding
    `setAttribute("style")`), MIME-sniffing protection headers, and `Referrer-Policy: no-referrer`—syncing `AGENTS.md`,
    `ui-architecture-and-ux/SKILL.md` (`*.dom.ts`), and `review-loop/references/checklist.md` in lockstep.
- [x] **Standalone release binary UX, launcher race fix, & serialized multi-OS releases:**
  - Fix `server_launcher.py`'s foreign-port readiness race; auto-select a free loopback port (`:3000` falling back to `:0`),
    coordinate single-instance reuse via std `File::try_lock()` in the local user-data / `$XDG_RUNTIME_DIR` directory plus an
    authenticated `/api/health` handshake (avoiding stale PID reuse), open the default browser safely without shell `&`/`#`
    mangling (gating `DISPLAY`/`WAYLAND_DISPLAY` and `Stdio::null()` on Linux/WSL), support `--port` / `--no-open` /
    `--version` (disabling idle-exit under `--no-open` dev supervision, with a wall-clock-aware `>= 20 s` disconnect grace
    window), and document macOS 15+ (`System Settings -> Privacy & Security -> Open Anyway` and quarantine removal) plus
    Windows SmartScreen.
  - Run `embed-assets` checks across Linux, Windows, and macOS in CI; serialize release workflows (`cancel-in-progress: false`,
    `fetch-depth: 0` with `--tags` and ancestor checks on `<last-release-tag>..HEAD`); and stamp `MAJOR.MINOR.PATCH` (`X.Y.Z`)
    via `option_env!` with `--locked` and zero bot commits on `main`.

---

## Phase 2 — Multilayer Cargo Workspace, SIMD/FMA Policy, Two-Tier Tests, & `tsc -b` UI Split

Enforce unidirectional layering natively via Cargo workspace crates and composite `tsc -b` project references while
establishing standard complex-plane orientation, hardware SIMD/FMA rules, unidirectional UI state, and two-tier verification.

- [ ] **Initial 4-crate Cargo workspace under `crates/**` (growing organically to 7–8 crates):**
  1. `fractal_core` (`cartesian_space`—**flipping screen $+y$ so `+Im(c)` points upward** to standard mathematical complex
     orientation before coordinates are persisted; `palette`; `safe_image` with a `1 KiB` `64x64`-tile atomic dirty bitmask;
     compact 2-bit-per-cell / `u32`-index `FloodFill` structures; shared atomic `TaskControl`) — zero external dependencies and
     zero OS-thread or wall-clock calls.
  2. `fractal_engine` (`fractals`, `render`, cooperative `StepOutcome::Yield` time-slice hook for single-threaded hosts, and
     upcoming shading, strip rendering, and history logic) — depends **only** on `fractal_core` (plus `fractal_math` and
     `fractal_formula` in Phases 8–9; zero `serde`, `serde_json`, `axum`, `tokio`, `rust_embed`, host PNG codecs,
     `std::thread::spawn`, or `Instant::now()`, taking injected monotonic timestamps).
  3. `fractal_state` — pure `serde` + `serde_json` schema (`schemaVersion`), codec, and fallible `TryFrom` untrusted
     input-validation adapter crate depending on `fractal_core` and `fractal_engine` (zero `tokio` or `axum`), shared DRY
     across `fractal_server` and `fractal_wasm`.
  4. `fractal_server` (`main.rs`, native `thread_worker`, OS-thread `RenderHandle`, OS user-dir storage, streamed PNG exports,
     and `server/{api,assets,frame_encoder}.rs`) — first-class native 64-bit compute, HTTP/WebSocket, and high-RAM/CLI host.
- [ ] **Scoped `unsafe_code`, `x86_64` AVX2/FMA + `aarch64` NEON dispatch, & two-tier verification gates:**
  - Set workspace `unsafe_code = "deny"` (with `undocumented_unsafe_blocks` and `multiple_unsafe_ops_per_block` warnings) while
    keeping `#![forbid(unsafe_code)]` on domain crates, isolating `< 150` LoC of audited `#[expect(unsafe_code)]` strictly
    inside `fractal_wasm` FFI/TLS glue and isolated `x86_64` AVX2+FMA (`f64x4`) and `aarch64` NEON (`float64x2_t`)
    runtime-dispatch modules (using Rust 2024 safe target-feature value intrinsics with per-lane Brent cycle detection).
  - Allow `clippy::suboptimal_flops` where plain `*`/`+` avoids software `libm::fma` calls on baseline `x86-64-v1` and `wasm32`
    (removing redundant `mul_add` from exact dyadic grid math in `sampler.rs` and `CartesianSpace` so coordinates stay
    consistent across targets).
  - Preserve full release LTO (`lto = true`, single code-generation unit), mark cross-crate hot-path helpers `#[inline]`, scope
    `check-embed` to `-p fractal_server`, check workspace intra-doc links (`cargo doc --no-deps` under `-D warnings`), add an
    exhaustive `test_ci.py` crate/tsconfig path-coverage check, and establish a **two-tier deterministic test harness**:
    **`make check`** (`< 2.0 s` debug `cargo test`, unit/contract/bundle smoke) plus **`make check-deep`** (`cargo miri test`
    on `unsafe` FFI/SIMD/atomic modules plus `--release` deep-zoom numerical oracles, parser fuzz corpora, and headless `wgpu`
    shader parity).
- [ ] **Composite `tsc -b` multilayer UI & unidirectional `AppStateSnapshot` reconciliation:**
  - Route `"composite": true` and `"emitDeclarationOnly": true` `.d.ts` and `.tsbuildinfo` outputs cleanly to `target/`
    (resolving `TS6310` and `TS5096` under `allowImportingTsExtensions`), enforce strict `ESNext` (`core-common`), `DOM`
    (`core-dom`), and `WebWorker` (`core-worker`) `lib` isolation (keeping `OffscreenCanvas` transfer types out of pure
    `core-common`), and build `src/server/` and `src/web/` from dedicated Vite roots.
  - Export Wasm FFI entrypoints with `#[unsafe(export_name = "strictCamelCase")]` typed in `*.api.ts` so Terser `/_$/` mangling
    and `project/identifier-case` stay aligned, and replace one-shot closure-owned `mount*Settings` state with a single
    idempotent **`AppStateSnapshot` + `sync_(state)`** store ready for Undo/Redo, Reconnect, Presets, and `#...` share links.
- [ ] **Agentic governance & `review-loop` path-routing sync (`.agents/`):**
  - Update `review_loop/rubric.py` (`SPECIALIST_RULES` and `test_rubric.py`) for `crates/**` and `core-{common,dom,worker}` +
    `{server,web}` so `systems-concurrency-math` and `ui-layout-css-a11y` never lose specialist path coverage, and sync
    `AGENTS.md` (`unsafe_code = "deny"` SIMD/FFI isolation), `git-workflow/SKILL.md` (multi-crate workspace +
    `make check-deep`), `wire-protocol-and-fractals/SKILL.md` (`fractal_state` DTOs), and `ui-architecture-and-ux/SKILL.md`
    (`AppStateSnapshot`).

---

## Phase 3 — `fractal_wasm` GitHub Pages App, Dirty-Tile + Frame-Ack Streaming, & Benchmarks

Ship `fractal_wasm` on GitHub Pages early—so every phase from Phase 4 onward lands on desktop and web simultaneously—while
keeping `fractal_server`'s WebSocket transport lean via atomic dirty-tile bitmasks and client frame-ack back-pressure.

- [ ] **Shared-memory `fractal_wasm` & GitHub Pages PWA (`src/web/`):**
  - Compile `fractal_wasm` (`wasm32-unknown-unknown` via pinned `nightly-YYYY-MM-DD` `-Z build-std=std,panic_abort`) using
    per-invocation target feature flags and isolated target directories for **both** the threaded
    `+atomics,+bulk-memory,+mutable-globals,+simd128` `.wasm` and the cooperative time-sliced (`StepOutcome::Yield` every
    ~`8–12 ms`) single-worker non-atomic `.wasm` fallback (active on first-visit pre-SW loads, `Shift+Reload`, Firefox Private
    Browsing, and restricted WebViews, with a clear UI status note when `Threads` is locked to `1`).
  - Serve Safari-compatible cross-origin isolation headers (`same-origin` opener and `require-corp` isolation) in
    `fractal_server`, `vite.config.ts`, and a root-scope `./sw.js` compiled from `sw.ts` (`ServiceWorkerGlobalScope`, network
    pass-through, guarding `request.cache === "only-if-cached" && request.mode !== "same-origin"` for DevTools and
    `Shift+Reload` loops).
  - Drive the blocking `Coordinator Worker` via a shared-memory command ring and `Atomics.notify` (never starving JS
    `onmessage`), initialize raw Wasm worker `__stack_pointer` and `__wasm_init_tls` _before_ calling any Rust `extern "C"`
    entrypoint (using static `.js` worker assets for `worker-src 'self'` CSP and never calling `worker.terminate()`), refresh
    `Uint32Array(memory.buffer)` views after `memory.grow`, negotiate `WebAssembly.Memory`
    (`2 GiB -> 1 GiB -> 512 MiB -> 256 MiB`) paired with a **dynamic Wasm memory governor** (capping default backing-store
    pixels/DPR and dropping old buffers _before_ allocating replacements on `Resize` so `256 MiB` iOS Safari never OOM-aborts),
    and publish serialized GitHub Pages releases (handling initial zero-tag deployments).
- [ ] **Shared binary frame golden vector + `64x64` dirty-tile bitmask & frame-ack streaming (`fractal_server` <->
      `src/server/`):**
  - Commit a shared deterministic binary frame fixture verified by `server/frame_encoder.rs` and `frame.decoder.ts` in
    `make check`, and embed `(acknowledged_seq, pass_index, viewport_pose)` in the frame header to anchor Phase 4 reprojection.
  - Stream **only modified `64x64` pixel tiles** tracked by `SafeImage`'s `1 KiB` atomic dirty bitmask (**skipping RLE and
    per-connection `prev_pixels` shadow-buffer bloat**), replace blind `33 ms` polling with **client `rAF` frame-ack
    back-pressure** (`<= 1–2` frames in flight, scaling up to 120 Hz on fast coarse passes while auto-throttling 4K/8K
    transfers cleanly), and union dirty rectangles across `rAF` ticks before `putImageData`.
- [ ] **Zero-dependency Rust release benchmark (`examples/bench_render.rs`) & dual-host skill sync:**
  - Time canonical exterior, boundary, and interior scenes with `std::time::Instant` outside `make check` to track `ms`,
    `Mpx/s`, `ns/iter`, and dirty-tile encode throughput.
  - Update `wire-protocol-and-fractals/SKILL.md` and `checklist.md` so every new fractal or setting wires across **both**
    `fractal_server` (dirty-tile/frame-ack WS) and `fractal_wasm` (shared-memory command ring, `__stack_pointer` /
    `__wasm_init_tls` init order, zero `worker.terminate()`, `StepOutcome::Yield`, and `256 MiB` memory governing).

---

## Phase 4 — 120–240 Hz Gesture Reprojection, Rich Navigation, HUD/Status Bars, & Cost Stealing

Deliver rubber-band-free 120–240 Hz gesture reprojection, multi-touch/keyboard/rotation controls, a Preset Gallery, scalable
top/bottom HUD chrome, AA accessibility, and `u64` cost-aware work stealing across desktop and web.

- [ ] **Idempotent reconnect & visibility-gated multi-tab handoff:** Reconcile repeat `ServerInit` via `AppStateSnapshot`
      without DOM duplication, gate auto-reconnect on tab visibility/focus to prevent two-tab eviction loops, and show a subtle
      disconnected badge on `src/server/`.
- [ ] **120–240 Hz `ack_seq`-anchored transient reprojection & rich canvas navigation:**
  - Wrap canvases in a permanent `<div id="viewport-stage">` owning all pointer/wheel/touch listeners (preserving scaled
    bitmaps across window resize instead of flashing black, and enabling seamless 2D <-> WebGPU `<canvas>` swapping in Phase
    10).
  - Double-buffer committed frames in the Worker and apply only the **unacknowledged gesture residual** $T_{\text{current}}
    \circ T_{\text{ack}}^{-1}$ from the frame header's `(acknowledged_seq, pass_index, viewport_pose)`, compositing coarse
    `1/4096` blocks _under_ sharp `1x` reprojection bitmaps during active drags to eliminate rubber-banding and
    resolution-shock flicker.
  - Coalesce pointer/wheel/slider inputs per `rAF`, separate touchpad-pinch (`ctrlKey` wheel) vs. mouse-wheel sensitivity, and
    add two-finger pinch+pan+rotate, keyboard pan/zoom (`Arrows`, `+`/`-`, single-pointer non-drag alternatives, and fixed
    `TEXTAREA`/`Home`/`range` focus scoping), double-click zoom, `Shift+Drag` marquee zoom, an isolated-preview
    **Mandelbrot-to-Julia picker** (supporting tap/reticle selection on touchscreens plus string coordinate inputs), a curated
    **Preset Gallery** and `?` shortcut cheat-sheet, and **viewport rotation ($\theta$)**—keeping $\theta = 0$ on the
    row-hoisted `cy` fast path and evaluating $\theta \neq 0$ from global pixel origins via CPU `(cos_theta, sin_theta)` and
    plain `*`/`+` for tile-split bit-exactness without software `libm::fma`.
- [ ] **Scalable top HUD bar, bottom status bar, `Ctrl+Z` Undo/Redo, & AA accessibility / mobile polish:**
  - Split chrome into a compact **top-left HUD action bar** (`Settings`, `Presets`, `Undo`/`Redo` on coalesced settle
    checkpoints—decoupled from browser `history.pushState`—`Reset`, `Julia Pick`, `Nucleus Find`, `Share`, `Save`, collapsing
    secondary actions into `"More"` on narrow screens) and a **bottom status bar** (phase-aware progress/ETA, shared non-modal
    toast feedback, and optional collapsible coordinate/magnification readout), respecting `100dvh` and
    `env(safe-area-inset-*)`.
  - Implement full WAI-ARIA `tablist`/`tab`/`tabpanel` roving `tabindex`, `aria-expanded` and `Escape` focus return,
    `<fieldset>` group labels, `aria-pressed` swatches, milestone-only `aria-live` announcements, `prefers-reduced-motion` and
    photosensitive flash-rate caps on overlays/palette cycling, `>= 4.5:1` default panel contrast (`>= 75%` default opacity
    with a safe floor and adaptive borders), scroll-isolated `.tab-content` (removing `resize: both` inline style lock-in),
    `>= 24–44px` coarse-pointer hit targets, and a ~45%-height mobile peek-sheet that leaves the fractal visible while
    adjusting controls.
- [ ] **Palette ergonomics, `1x` interior mask reuse, & `u64` summed-area cost-aware work stealing:**
  - Anchor `Add`/`Remove` actions above swatches, add gradient-bar stop selection/reordering and cyclic phase offset/animation,
    reuse `1x` interior masks to skip interior allocation/traversal on `4x`–`4096x`, and guide `Renderer` work stealing and ETA
    with a **`u64` summed-area table** (`128 x 64 = 64 KiB`, immune to `u32` overflow past `262k` iterations) tracking actual
    executed loop steps (excluding 0-step cardioid/bulb shortcuts) plus parent-to-child exponentially weighted moving-average
    rate inheritance.

---

## Phase 5 — `16 B/px` Quantized `1x` Cache, `FloatExp` Smooth/DE/3D Shading, `Oklab`, & 12-Bit LUTs

Enable instant 60–120 FPS client-side `1x` re-shading and global histogram mapping while eliminating high-iteration float
quantization, derivative overflow, `0/0` normal spikes, muddy gradient midpoints, and 1-LSB LUT drift.

- [ ] **Memory-governed `16 B/px` `1x` cache, inter-pass CDF barrier, & Worker-local 60–120 FPS re-shading:**
  - Pack `(iter: u32, frac: u16, normal_angle: i16, log_de: f32, flags_basin: u32)` into **`16 B/px`** (`128` bits via
    tear-free SoA atomic planes / generation tags and `Vec::try_reserve` governed by Wasm memory headroom) so smooth coloring
    preserves fractional precision past `1,000,000+` iterations without blowing mobile heaps.
  - Enforce a `Renderer` barrier after `1x` when global histogram CDF is active (forcing `1x` if unchecked and excluding
    trapped interior pixels), rotate cached normals by $-\theta$, transfer `1x` shading planes to the Worker once `1x`
    completes so 2D circular light-pad, keyboard/numeric angle controls, and palette sliders re-shade locally at 60–120 FPS
    without `2 GB/s` WebSocket pixel floods, **skip directly to `4x`–`4096x` AA refinement** on drag release without
    recomputing `1/4096`..`1x` orbits, and fold `Overlay` toggles into `General`/`Render` so `Shading` fits cleanly as the 5th
    tab within `310px`.
- [ ] **Mode-specialized smooth escape, `FloatExp` derivatives, `Oklab` gamut clamping, & 12-bit round-trip-exact LUTs:**
  - Keep plain integer kernels register-pure while raising smooth/3D `bailout_sq` ($\text{bailout\_sq}^d < \text{f64::MAX}$
    with `!(norm_sq < bailout_sq)` `NaN`-safe exit), normalizing leading coefficients by **$d - 1$** ($\ln R +
    \frac{\ln |a_d|}{d - 1} > 0$), applying `rem_euclid` cyclic wrapping, and guarding two-step convergent smoothing against
    $\delta_{n-1} \ge 1$ pre-image-bulb `NaN` rings and $\delta_n == 0$ mantissa underflow.
  - Guard disconnected Julia $z'_n == 0$ (`0/0`) in DE and 3D normals, scale running derivatives via `FloatExp` so $|z'_n|^2$
    never overflows at $10^{-12}..10^{-305}+$, clamp `Oklab -> linear sRGB` channels to `0.0..=1.0` before gamma encoding
    (matching CSS `linear-gradient(in oklab ...)` in `color.settings.ts`), and average sub-samples via half-bit rounded 12-bit
    (`4 KB` L1-resident) round-trip-exact `sRGB <-> linear` LUTs (`forall s: lin12_to_srgb8[srgb8_to_lin12[s]] == s`)—syncing
    `ui-architecture-and-ux/SKILL.md` and `checklist.md` with `#viewport-stage`, top HUD / bottom status chrome, the 5-tab
    `Shading` layout, and Worker-local `1x` re-shading.

---

## Phase 6 — Crash-Safe Persistence, On-Demand Share Links, & Streamed RGB Save-Only Mode

Persist sessions and user creations safely, share lossless PNGs and exact GitHub Pages links across platforms, and stream
multi-gigapixel exports without RAM blowups or premature server shutdowns.

- [ ] **Crash-safe persistence & isolated user files:**
  - Persist versioned (`schemaVersion`) JSON state with string/hex-ready coordinate fields, storing volatile `session.json`
    separately from user `bookmarks.json` and `palettes.json` in OS user directories (`%APPDATA%`, `$XDG_CONFIG_HOME` /
    `$XDG_DATA_HOME`, `~/Library/Application Support`) via debounced temp-write + `sync_all` + Windows-AV-retry `rename`, a
    **startup-only** dirty-boot sentinel (armed only across boot restore and initial coarse pass so `Ctrl+C` never wipes
    sessions), `--reset-session`, and namespaced `IndexedDB`/`localStorage` (`fractal-explorer:v1:*`, also boot-sentinel
    guarded) plus JSON export/import on web (`#...` URL hash takes precedence on fresh tab open).
- [ ] **Chunk-filtered PNG metadata, on-demand `#...` share URLs, & inflation/resource bounds:**
  - Walk PNG `(len, type)` chunk headers on the client to extract **only** the `<= 64 KiB` fractal metadata chunk (skipping
    multi-MB `iCCP`/`eXIf` pre-image-data chunks), generate canonical GitHub Pages `#...` share links **on demand** in a
    `Share` dialog using compact **hex/base64url binary mantissa + exponent** (`O(L)` exact `0-ULP` round-trip without
    `history.replaceState` rate-limit errors, prompting embedded-PNG sharing above ~`2 KB`), and enforce strict
    post-decompression (`<= 64 KiB`), string-length, exponent, and degree bounds in `fractal_state` (backed by hostile-input
    fuzz corpora in `make check-deep`).
- [ ] **Direct-to-disk server PNG exports & decoupled Save-Only Mode:**
  - Keep `fractal_engine` producing pure raw RGB pixel strips (`3 B/px`), using the small `#![forbid(unsafe_code)]` pure-Rust
    `png` crate in native host crates (`fractal_server` and Phase 10 CLI `fractal_gpu`, verified by exact Rust PNG round-trip
    decode tests in `make check`) and native browser `CompressionStream("deflate")` / `OffscreenCanvas.convertToBlob` on
    `fractal_wasm`.
  - On `fractal_server`, stream Save-Only exports **directly to disk** inside a dedicated export directory (`--output-dir` CLI
    override, accepting only sanitized `[A-Za-z0-9_-]` filename stems over WebSocket via `.png.part` + `sync_all` + atomic
    rename and incrementing the server's active-job idle-exit refcount so exports finish cleanly even if the browser closes,
    streaming lightweight progress + downsampled preview strips while connected); on `fractal_wasm`, open `showSaveFilePicker`
    synchronously inside the click gesture on Chromium with RAM-capped `Blob` fallback warnings on Safari/Firefox.
  - Run a fast `1x` histogram pre-pass (or reuse viewport CDF) when Global Histogram CDF is active, evaluate each `>= 256`-row
    strip's bottom seam row independently for `FloodFill`/`MarianiSilver`, and drive web export progress via Worker timers
    (acquiring optional foreground screen wake lock on Main Thread only while visible).

---

## Phase 7 — Expanded Built-In Fractals, `FloatExp` $2\times 2$ Real Jacobians, & Smith Division

Expand register-resident native kernels across non-holomorphic folding and convergent root-finding families ahead of deep-zoom
perturbation and the general formula compiler.

- [ ] **Escape-time & non-holomorphic folding kernels:** Add **Burning Ship** (using the upright conjugated recurrence
      `(|Re(z)| - i|Im(z)|)^2 + c` so it renders mast-up with bow on the left at $\theta = 0$ under upward `+Im(c)`, while
      Phase 9 supports either sign), **Tricorn / Mandelbar**, **Celtic**, and integer-power **Multibrot**—forcing `Scanline`
      (`effectiveStrategy`) across **Burning Ship, Tricorn, Celtic, and Newton** alike, and propagating a **shared-exponent
      `FloatExpJacobian` (`[f64; 4] + i32`)** for $2\times 2$ real cotangent pullback $J_n^T z_n / |z_n|^2$ with rank-1
      fold-pre-image zero-norm ($\|J_n^T z_n\| == 0$) guards so non-holomorphic DE and 3D normals never overflow past `10^-150`
      or produce `0/0 = NaN` spikes.
- [ ] **Overflow/zero-safe convergent Newton kernels:** Add built-in **Newton fractals** (`z^3 - 1`, `z^4 - 1`, canonical
      polynomials) using Smith scaled complex division with immediate zero-denominator/`NaN` bailout (guarding critical points
      such as $z_0 = 0$) and pre-image-safe two-step smooth plus deterministic canonical root-basin shading—updating
      `AGENTS.md` to permit guarded division in rational kernels.

---

## Phase 8 — `fractal_math`, Pinned-Window BLA, Dual-Orbit Julia Rebasing, & Deep Zoom

Extract a dedicated zero-dependency `fractal_math` crate and break past the `f64` precision floor (~`10^-15`) using Bilinear
Approximation (BLA), critical-point dynamic rebasing, and memory-bounded checkpoint orbit windows.

- [ ] **Dedicated `fractal_math` crate (`[profile.dev.package.fractal_math] opt-level = 2`):** Pure-Rust limb-array `BigFloat`
      (truncated schoolbook + Karatsuba with `deg_c`-scaled and `>= 2` truncation guard limbs, **50-line fixed-guard-digit
      decimal conversion** for text inputs, and exact hex/base64url mantissa serialization, covering past `10^-3,000`) plus
      `FloatExp` / `FloatExpComplex` (upgrading `CartesianSpace::scale_inv` and `Julia.c` past $10^{-324}$ while keeping
      `make check` `< 2.0 s`).
- [ ] **Pinned Window `0` + checkpoint `ReferenceOrbit`s, close-approach side-table, & nucleus finding:**
  - Store `262,144`-step `(f64, f64)` orbit windows (`4 MiB`) **paired with a sparse `Vec<(u32, FloatExpComplex)>` side-table**
    for close approaches ($|X_n| < 10^{-300}$ or $|Y_n| < 10^{-300}$ so $Z_n$ never flushes to `0.0` at `10^-500+`).
  - **Permanently pin Window `0` and its local BLA skip tree (`~14 MiB`)** alongside `BigFloat` orbit checkpoints every
    `262,144` iterations (`~200 KiB`) and multi-wavefront worker sample buckets (`4,096–16,384` samples/worker), reuse valid
    orbits across `Pan`/`Zoom`/`Rotate`, poll `interrupt_flag` every ~`4,096` steps in **both** `ReferenceOrbit` and per-pixel
    perturbation loops (`< 16 ms` cancellation), and support holomorphic Newton-Raphson plus backtracking line-search $2\times
    2$ real-Jacobian nucleus finding (crease-safe on real-axis $c_y = 0$ Burning Ships).
- [ ] **Direct Bilinear Approximation (BLA) & Mandelbrot / Dual-Orbit Julia / Burning Ship rebasing:**
  - Build **BLA** ($O(M)$ linear skip tables valid at $n = 0$ and after every rebase, rebuilding merged validity radii when
    $|\Delta c|_{\max}$ grows on zoom-out/pan, and clamping Burning Ship 1-step BLA radii to axis clearance
    $\min(2\varepsilon |Z_n|, |X_n|, |Y_n|)$).
  - Use **single-reference critical-point dynamic rebasing** ($|Z_m + \delta| < |\delta| \implies m \leftarrow 0$) on
    Mandelbrot and component-wise axis-fold checks on Burning Ship, **precompute a second Critical-Point Reference Orbit on
    Julia sets** ($Z^{\text{crit}}_0 = 0$, since $Z^{\text{view}}_0 = z_{\text{center}} \neq 0$), reserve secondary Pauldelbrot
    glitch orbits strictly for unresolved/multi-critical cases (forcing `Scanline` whenever multi-reference passes run),
    enforce bidirectional `FloatExp <-> f64` promotion/demotion around `10^-140` without per-pixel delta `CycleDetector` false
    positives, and verify with pre-periodic and sub-`10^-308` close-approach `BigFloat` oracles in `make check` (sparse probes)
    and `make check-deep` (`128x128` grids)—capturing deep-zoom/BLA/rebasing invariants in a dedicated progressive
    `.agents/skills/deep-zoom-perturbation/SKILL.md` skill and `checklist.md` so `AGENTS.md` stays `< 15,000` bytes.

---

## Phase 9 — `fractal_formula`, $O(M)$ Forward-Mode AD, Soundness Analysis, & CPU Bytecode VM

Add a dedicated `fractal_formula` crate compiling user equations via $O(M)$ Forward-Mode Automatic Differentiation to a
register/SIMD CPU Bytecode VM (keeping 100% of GPU shader emission deferred to Phase 10), paired with a wide Formula Drawer.

- [ ] **Depth- & degree-bounded Pratt parser + $O(M)$ Forward-Mode AD over CSE/SSA DAG IR:**
  - Parse formulas with strict AST recursion, node, **and propagated total polynomial degree (`<= 32`) caps** (blocking
    composed `((((z^8)^8)^8)^8)` degree blowups), lowering Forward-Mode Dual, holomorphic 3-Jet, or **$2\times 2$ real-Jacobian
    matrix Newton** (when `conj`/`re`/`im`/`abs` appear, guarding `abs(0)` `0/0`) over a CSE/SSA DAG IR in strictly $O(M)$ ops.
  - Pair with canonically quantized/sorted deterministic root-basin coloring, `.to_bits()` signed-zero cycle checks across
    branch cuts, and typing-debounced diagnostics plus capability badges (`effectiveStrategy`, `perturbationSupported`) inside
    a **collapsible Formula Editor drawer (`min(520px, 100vw - 20px)`)**.
- [ ] **Polynomial interior-skipping preconditions & multi-critical perturbation:**
  - Enable `FloodFill`/`MarianiSilver` only when static analysis proves: (1) $F(z, c)$ lowers to a bivariate polynomial with
    `deg_z >= 2`, bounded `deg_c`, and dynamic escape radius $R > |a_d|^{-1/(d-1)}$, (2) $z_0$ and $c$ are holomorphic
    polynomials in the **same** complex screen variable $\zeta$, (3) `NaN`-safe `!(norm_sq < bailout_sq)` infinity bailout, and
    (4) uniform interior shading under single-pass evaluation; otherwise fall back to `Scanline`.
  - Lower degree-bounded binomial delta recurrences, BLA, and simultaneous root-found critical-point ($\partial F / \partial
    z = 0$) secondary reference orbits for polynomial ASTs.
- [ ] **CPU Register/SIMD Bytecode VM:**
  - Emit a `Copy`, zero-allocation register/super-instruction and lane-compacted SIMD `BytecodeVM` (sharing identical
    binary-power lowering and hardware-FMA gating between `eval_ast` and `BytecodeVM` for `0-ULP` scalar parity, with
    `4,096`-step interrupt polling and narrow `#[expect(clippy::cognitive_complexity)]` strictly on the hot dispatch
    loop)—documenting parser, AD, soundness, and VM parity rules in `.agents/skills/formula-and-gpu/SKILL.md` and
    `checklist.md`.

---

## Phase 10 — Co-Located Browser WebGPU, `fractal_formula` Shader Code Generation, & Opt-In `fractal_gpu`

Consolidate 100% of GPU work at the end—accelerating built-in fractals, deep-zoom perturbation, `1x` re-shading, and
`fractal_formula` SSA DAGs via browser WebGPU without WebSocket VRAM round-trips, `128 MiB` overflows, or TDR driver resets.

- [ ] **Co-located uniform browser WebGPU, native desktop `BigFloat` orbit assist, & safe canvas switching:**
  - Run interactive GPU pixel rendering **100% uniformly in browser WebGPU** across both `src/web/` and `src/server/`
    (eliminating `48`-bit `df64` vs. `53`-bit `f64` seams and PCIe/WebSocket read-backs; on `src/server/`, `fractal_server`
    computes fast native 64-bit `BigFloat` `ReferenceOrbit` and BLA windows and streams those compact `~4 MiB` tables to
    browser WebGPU), while placing opt-in native `wgpu` in `[workspace] exclude` `fractal_gpu` strictly for headless CLI,
    multi-gigapixel exports, zoom video rendering, and `make check-deep` shader parity CI tests.
  - Present via a persistent 8-bit RGBA `GPUTexture` and UV-reprojection blit shader (sharing Phase 4's `ack_seq` `3x3` affine
    matrix for 120–240 Hz gestures and 32-bit integer **2D storage textures** for 120 FPS `1x` re-shading, exempt from
    `128 MiB` storage-buffer caps), swapping dedicated 2D / WebGPU `<canvas>` elements inside `<div id="viewport-stage">` for
    seamless GPU toggling and `device.lost` CPU fallback.
- [ ] **Spatial `512x512` + `< 16 ms` TDR-paced slicing, uniform-XOR Veltkamp `df64`, `FloatExp32` deltas, & shader emitter:**
  - Outer-slice **spatially (`<= 512 x 512` x `1..4` sub-samples = `16–64 MiB` constant VRAM, strictly `< 128 MiB`
    `maxStorageBufferBindingSize` even at 8K)** and inner-slice `< 16 ms` bounded `for (var i: u32 = 0u; ...)` iteration
    windows paced to `<= 2` in-flight submissions via `queue.onSubmittedWorkDone()`, validating `(render_id, generation)`.
  - Implement WebGPU `df64` via Veltkamp bit-cast splitting with **runtime uniform-zero XOR barriers** (so Tint/Naga/DXC
    `InstCombine` cannot fold splits back to `f32`), promote **perturbation deltas $\delta_n$, small $Z_n$, BLA coefficients,
    and derivatives** to `FloatExp32` / `FloatExpDf64` past `~10^-30` (overcoming `f32`'s `10^-38` exponent floor), and add the
    **`SSA DAG` WebGPU compute-shader emitter** (`let t_k = ...;` bindings, sanitized `t0..tN` identifiers) to
    `fractal_formula`—validating all static and emitted shaders on CPU inside `fractal_gpu` (`make check-deep`, zero extra
    crates in the default `Cargo.lock`) via `naga`'s front-end parser and validator (no GPU required, plus recommending the
    WebGPU shader language-server extension in `.vscode/extensions.json`) and extending
    `.agents/skills/formula-and-gpu/SKILL.md`, `review_loop/rubric.py` (`fractal_gpu/` and shader routing), and `checklist.md`
    with `< 128 MiB` slicing, TDR pacing, and `df64` barrier invariants.

---

## Stretch Goals

- [ ] **Extreme deep zoom past `10^-20,000` (overflow-safe 64-bit NTT `BigFloat`):**
  - Extend `fractal_math::BigFloat` with pure-integer 64-bit Number-Theoretic Transform (NTT) multiplication ($p = 2^{64} -
    2^{32} + 1$ over 16-bit split words up to $N = 65,536$, or 3-prime CRT)—pairing directly with Phase 8's pinned-Window-0 and
    checkpoint orbits, BLA skip tables, and hex/base64url share payloads to scale past `10^-20,000`–`10^-100,000`.
- [ ] **Meromorphic rational AST deep-zoom perturbation:**
  - Extend `fractal_formula` with cancellation-free rational quotient cross-differences ($P(z, c) / Q(z, c)$), pole/zero chart
    switching, and critical-point reference anchors _(omitting invalid directional bailouts on essential singularities of
    `exp`/`sin`/`cos`)_.
- [ ] **Seam-free annular fractal zoom video generation:**
  - Render outer-75% annular over-sampled (`>= 4x` per axis) `(iter, frac, log_de, normal)` keyframes (**paged/streamed to disk
    on native 64-bit `fractal_server` / `fractal_gpu` and capped to `<= 1080p` on `wasm32` to stay within `4 GiB`**),
    **evaluate DE/3D shading per sub-pixel at each video frame's `scale_inv(t)` before linear-RGB downsampling**, and export
    PNG sequences or pipe raw frames to `PATH`-resolved `.exe` `ffmpeg` (**never searching `CWD` on Windows**, sanitizing
    non-`-` output paths, and draining `stderr` concurrently with strict zero-WS-arg security).

---

## Side Quests

- [ ] **Revisit work-stealing split & section-completion overlay design:**
  - Re-evaluate how `FrameState` (`render/frame.rs`), `server/frame_encoder.rs`, and `OverlayRenderer`
    (`worker/overlay.renderer.ts`) track, stream, and visualize active worker regions, split seams, cropped strips, and
    completed tiles—exploring cleaner telemetry representations or alternative visual treatments alongside progressive passes.
