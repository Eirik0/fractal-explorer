<!-- cSpell:words fmadd vceqq vcltq vfmaq -->

# Domain Proofs M1: IEEE-754 Viewport Bounds & Escape-Time Kernels

This document establishes the mathematical, IEEE-754 binary64, and complex-dynamical invariants
referenced via `proof-ref:` anchors across `fractal_core` and `fractal_engine` (see
[`concurrency_01_atomics_and_tiles.md`](./concurrency_01_atomics_and_tiles.md) for lock-free tile
publication and cooperative interrupt proofs).

## Per-Pixel Mantissa ULP Floor and Subnormal Guard

**Symbols:** `MIN_PIXEL_RELATIVE_STEP`, `ROTATED_MIN_PIXEL_RELATIVE_STEP`,
`CartesianSpace::{is_valid, rotated_row, set_image_size, transform_point, transform_x}`,
`CartesianSpace::transform_y`, `RotatedRow::transform_x` in
`crates/fractal_core/src/cartesian_space.rs`.

`CartesianSpace` maps screen coordinates $(i, j) \in [0, W) \times [0, H)$ (screen $+y$ downward)
onto complex coordinates $c = x + i y$ ($+\operatorname{Im}(c)$ upward) from top-left origin $(x_0,
y_0)$, pixel step $s = \text{scale\_inv} > 0$, and orientation angle $\theta \in (-\pi, \pi]$:

$$
x(i, j) = (x_0 + j s \sin\theta) + i s \cos\theta, \qquad y(i, j) = (y_0 - j s \cos\theta) + i s
\sin\theta.
$$

**Claim:** Let $\varepsilon = 2^{-52}$ (`f64::EPSILON`), $\eta = 4\varepsilon = 2^{-50}$
(`MIN_PIXEL_RELATIVE_STEP`), $\eta_{\text{rot}} = 8\varepsilon = 2^{-49}$
(`ROTATED_MIN_PIXEL_RELATIVE_STEP`), and $M = \max_{k \in \{00, 10, 01, 11\}} \max(\lvert C_k.x
\rvert, \lvert C_k.y \rvert)$ across all four corners of $[0, W] \times [0, H]$. Enforcing $s \ge
\max(M \cdot \eta,\; 2^{-1022})$ when $\theta = 0$ and $s \max(\lvert \cos\theta \rvert, \lvert
\sin\theta \rvert) \ge \max(M \cdot \eta_{\text{rot}},\; 2^{-1022})$ when $\theta \ne 0$ keeps the
dominant pixel step normal ($\ge 2^{-1022}$) and maps adjacent horizontal and vertical integer
pixels ($W, H < 2^{32}$) to strictly distinct finite binary64 points separated by at least $2$ ULPs
across the entire viewport.

**Proof:**

1. For any finite binary64 value $v$ with $|v| \le M$ and $M \ge 2^{-1022}$, $\operatorname{ulp}(v)
   \le 2^{\lfloor \log_2 M \rfloor - 52} \le M \cdot 2^{-52} = M \varepsilon$.
2. Because $M \ge |v|$ everywhere inside the viewport, $s \ge 4 M \varepsilon \ge 4
   \operatorname{ulp}(v)$ at every interior and binade-boundary point alike. Since $1 \le i + 1 \le
   W < 2^{32}$ and $s \ge 2^{-1022}$, $0 \le i \cdot s < (i + 1) \cdot s \le 2^{32} s$, so across
   the two round-to-nearest-even evaluations of $\hat{x}(k) = \operatorname{fl}(\operatorname{fl}(k
   \cdot s) + x_0)$ ($k \in \{i, i + 1\}$), each product rounds by at most
   $\frac{1}{2}\operatorname{ulp}((i + 1) s) \le 2^{-21} s$ and each addition rounds by at most
   $\frac{1}{2}\operatorname{ulp}(\hat{x}) \le \frac{s}{8}$. Subtracting all four endpoint rounding
   errors yields $\hat{x}(i + 1) - \hat{x}(i) \ge s - 2(2^{-21} s) - 2\left(\frac{s}{8}\right) =
   \left(\frac{3}{4} - 2^{-20}\right) s \ge (3 - 2^{-18})\operatorname{ulp}(v) > 2
   \operatorname{ulp}(v)$ (and $\ge 3 \operatorname{ulp}(v)$ on the discrete binary64 lattice),
   ensuring $\hat{x}(i + 1) > \hat{x}(i)$ and $\hat{y}(j + 1) < \hat{y}(j)$ without pixel staircase
   collapse.
3. When $\theta \ne 0$, affine linearity of $c(i, j)$ over the convex rectangle $[0, W] \times [0,
   H]$ guarantees that $|x(i, j)|$ and $|y(i, j)|$ remain $\le M$ at every interior point and row
   anchor $(x_0 + j s \sin\theta,\; y_0 - j s \cos\theta)$. Because
   $\max(|\cos\theta|, |\sin\theta|) \ge 2^{-1/2}$, each endpoint evaluation performs two products
   bounded by $2^{32} s$ and two additions bounded by $M$ (losing at most $(1 + 2^{-20})
   \operatorname{ulp}(v)$ per endpoint, or $(2 + 2^{-19}) \operatorname{ulp}(v)$ across a pair),
   leaving dominant-component separation $\ge (8 - 2 - 2^{-19})\operatorname{ulp}(v) > 5
   \operatorname{ulp}(v) > 2 \operatorname{ulp}(v)$.
4. Near $(0, 0)$ where $M \cdot \eta < 2^{-1022}$, clamping the dominant step $\ge 2^{-1022}$
   (`f64::MIN_POSITIVE`) keeps adjacent-pixel deltas strictly in the normal binary64 range,
   preventing subnormal step underflow. $\square$

## Exponential Zoom Anchor Invariance

**Symbols:** `MAX_ZOOM_STEP`, `MAX_ZOOM_STEPS`, `MIN_ZOOM_STEP`,
`CartesianSpace::{apply_zoom_step, zoom}` in `crates/fractal_core/src/cartesian_space.rs`.

Larger command factors (clamped to $[-10.0, 10.0]$) decompose into at most $20$ sequential steps $z
\in [-0.5, 0.5]$. For each clamped zoom step $z \in [-0.5, 0.5]$ and screen anchor $(p_x, p_y)$ with
rotated unit offset $(r_x, r_y) = (p_x \cos\theta + p_y \sin\theta,\; p_x \sin\theta - p_y
\cos\theta)$, `zoom` updates:

$$
s' = s \cdot e^{-z}, \qquad \Delta s = s - s', \qquad x_0' = x_0 + r_x \Delta s, \qquad y_0' =
y_0 + r_y \Delta s.
$$

**Claim:** The rotated complex anchor $c_{\text{anchor}} = (x_0 + r_x s,\; y_0 + r_y s)$ (which
reduces to $(x_0 + p_x s,\; y_0 - p_y s)$ when $\theta = 0$) is algebraically invariant under
`zoom`, and applying $+z$ followed by $-z$ restores $s$ within $\le 4$ ULPs on a faithful ($\le
1$-ULP) host `libm::exp` ($\le 3$ ULPs under correctly rounded $\le 0.5$-ULP `exp`).

**Proof:**

1. Substituting $(x_0', y_0', s')$ at $(p_x, p_y)$ yields $x_0' + r_x s' = x_0 + r_x(s - s') + r_x
   s' = x_0 + r_x s$ and $y_0' + r_y s' = y_0 + r_y(s - s') + r_y s' = y_0 + r_y s$ (for $\theta =
   0$, $(r_x, r_y) = (p_x, -p_y)$). Because $\Delta s = s - s'$ is exact by Sterbenz's Lemma
   whenever $s' \in [s/2, 2s]$ (which holds across all $z \in [-0.5, 0.5]$ since $e^{-0.5} \approx
   0.6065 > 0.5$ and $e^{0.5} \approx 1.6487 < 2$), only a single multiply-add rounding ($\le 1.5$
   ULPs) occurs in $x_0'$ and $y_0'$.
2. Unlike linear magnification $s(1 - z)$ (where $(1 - z)(1 + z) = 1 - z^2 \ne 1$ drifts
   systematically on back-and-forth wheel ticks), $e^{-z} \cdot e^{z} = 1$ identically. Even when
   the intermediate scale $s' = \operatorname{fl}(s \cdot \operatorname{fl}(e^{-z}))$ crosses upward
   across a power-of-two binade boundary where $\operatorname{ulp}(s') = 2\operatorname{ulp}(s)$
   (e.g., $s = 2 - 5 \cdot 2^{-52}$ with $z < 0$), $\operatorname{fl}(s' \cdot
   \operatorname{fl}(e^{z}))$ differs from $s$ by at most $\le 4$ ULPs on a faithful ($\le 1$-ULP)
   host `libm::exp` ($\le 3$ ULPs when `exp` is correctly rounded within $\le 0.5$ ULP). $\square$

## NaN-Safe Bailout Polarities and Cycle Detection

**Symbols:** `CycleDetector::{check, new}` in
`crates/fractal_engine/src/fractals/cycle_detector.rs`; `iterate_loop_body` in
`crates/fractal_engine/src/fractals/scalar.rs`; `mandelbrot_4` in
`crates/fractal_engine/src/fractals/simd/avx2_fma.rs`; `mandelbrot_2` in
`crates/fractal_engine/src/fractals/simd/neon.rs`; `mandelbrot_2` in
`crates/fractal_engine/src/fractals/simd/wasm_simd128.rs`.

**Claim:** Every escape-time orbit loop terminates in at most `max_iter` steps even if $x^2 + y^2$
overflows to $+\infty$ or produces `NaN`, and Brent's `CycleDetector` detects exact IEEE-754
periodic orbits in $O(\lambda + \mu)$ steps without `NaN` false positives.

**Proof:**

1. Under IEEE-754-2019 §5.11, quiet ordered less-than (`<` in Rust scalar code, `_CMP_LT_OQ` in AVX2
   `_mm256_cmp_pd`, `vcltq_f64` in AArch64 NEON, and `f64x2_lt` in WebAssembly `simd128`) returns
   `false` (`0`) whenever either operand is `NaN` or $+\infty \ge B^2$.
2. Both allowed bailout polarities place `<` inside the positive continuation predicate:
   - Continuation form: `while x_sq + y_sq < 4.0 && iter < max_iter` exits immediately when
     `x_sq + y_sq` is $\ge 4.0$, $+\infty$, or `NaN`.
   - Early-exit form: `if !(norm_sq < bailout_sq) { break; }` negates the ordered `<` result in
     boolean logic, breaking on $\ge B^2$, $+\infty$, and `NaN` alike (whereas
     `norm_sq >= bailout_sq` evaluates to `false` on `NaN` and would fail to break).
3. In `CycleDetector`, exact equality (`==`, `_CMP_EQ_OQ`, `vceqq_f64`, `f64x2_eq`) returns `false`
   on `NaN`, preventing overflowed `NaN` lanes from being misclassified as trapped interior cycles,
   while power-of-two checkpoint doubling (`interval.saturating_mul(2)`) visits every period
   $\lambda \le \text{max\_iter}$ within at most $2 \cdot 2^{\lceil \log_2(\max(\mu, \lambda))
   \rceil} + \lambda$ iterations.
4. For Mandelbrot $z_{n+1} = z_n^2 + c$ from $z_0 = 0$, the main cardioid corresponds to fixed
   points $z = z^2 + c$ with $|2z| < 1$ ($c = \frac{\mu}{2}(1 - \frac{\mu}{2})$, $|\mu| < 1$),
   reducing algebraically to $q(q + (c_x - \frac{1}{4})) < \frac{1}{4} c_y^2$ with $q = (c_x -
   \frac{1}{4})^2 + c_y^2$, and the period-2 bulb $(c_x + 1)^2 + c_y^2 < \frac{1}{16}$ lies strictly
   inside $K$, safely short-circuiting to interior `max_iter`. $\square$

## Dyadic Subsample Exactness and Shift Rounding

**Symbols:** `PASSES`, `RenderPass` in `crates/fractal_engine/src/render/pass.rs`;
`PassSampler::new` in `crates/fractal_engine/src/render/task/sampler.rs`.

**Claim:** For every supersampled pass with $S = 2^k$ samples per axis ($k \in \{1, \dots, 6\}$,
$S^2 = 2^{2k} \le 4096$ total samples), subsample grid offsets introduce `0-ULP` representation
error and channel averaging `((sum + half) >> shift) as u8` computes exact round-half-up division
without integer division instructions.

**Proof:**

1. Because $S = 2^k$ is an exact power of two, `sub_step` $= 1 / S = 2^{-k}$ and `sub_start_offset`
   $= \frac{1}{2} \cdot 2^{-k} - \frac{1}{2} = -(2^{k} - 1) \cdot 2^{-(k+1)}$ have binary
   significands with at most $k + 1 \le 7 \ll 53$ bits, so both constants and every grid index $m
   \cdot 2^{-k}$ ($0 \le m < 2^k$) are exact dyadic rationals in binary64.
2. Each RGB channel sum satisfies $0 \le \Sigma \le 255 \cdot 2^{2k} \le 1{,}044{,}480 \ll
   u32::\text{MAX}$. With `shift` $= 2k$ and `half` $= 2^{2k - 1}$, integer right shift computes
   $\lfloor (\Sigma + 2^{2k - 1}) / 2^{2k} \rfloor = \lfloor \Sigma / S^2 + \frac{1}{2} \rfloor \in
   [0, 255]$, matching exact round-half-up arithmetic in 2 register ops. $\square$

## Hardware FMA Quarantine and Cross-ISA Bit-Exactness

**Symbols:** `KernelDispatch` in `crates/fractal_engine/src/fractals/simd.rs`; `fma_mul_add`,
`plain_mul_add` in `crates/fractal_engine/src/fractals/scalar.rs`; `mandelbrot_4` in
`crates/fractal_engine/src/fractals/simd/avx2_fma.rs`; `mandelbrot_2` in
`crates/fractal_engine/src/fractals/simd/neon.rs`; `mandelbrot_2` in
`crates/fractal_engine/src/fractals/simd/wasm_simd128.rs`.

**Claim:** Quarantining fused multiply-add inside `#[target_feature]` modules guarantees zero
software `libm::fma` calls on baseline `x86-64-v1` and `wasm32-unknown-unknown`, while preserving
`0-ULP` intra-host bit-exactness between 1-pixel (`eval_1`) and multi-lane SIMD (`eval_4` on
AVX2+FMA, `eval_2` on NEON and WebAssembly `simd128`) paths.

**Proof:**

1. On targets lacking baseline FMA instructions (`x86_64` without `-C target-feature=+fma` and all
   `wasm32-unknown-unknown` builds), `f64::mul_add(a, b, c)` lowers to an external call to software
   `fma(a, b, c)` (`~30–80` cycles of multi-word emulation per iteration, destroying register
   allocation). Banning unguarded `mul_add` via `.clippy.toml` and checking compiled PE `.idata` /
   ELF / Mach-O / Wasm symbol tables via `tarski check-symbols` proves `0` software `fma`/`fmaf`
   imports exist in shipping binaries.
2. In the quadratic recurrence, `next_x = (x_sq - y_sq) + cx` uses plain subtraction and addition
   from already-computed `(x_sq, y_sq)` across every ISA (preventing asymmetric $x^2 - y^2$ FMA
   cancellation drift), while `next_y` evaluates $\operatorname{fma}(2x, y, c_y)$ on `Avx2Fma`
   (`_mm256_fmadd_pd` paired with `#[target_feature(enable = "avx2,fma")]` scalar `f64::mul_add` in
   `eval_1`) and `Neon` (`vfmaq_f64` paired with `#[target_feature(enable = "neon")]` scalar
   `f64::mul_add` in `eval_1`), and plain `(x + x) * y + cy` on `Scalar` and WebAssembly `simd128`
   (`f64x2_mul` + `f64x2_add` paired with `scalar::*_plain` in `eval_1`). Thus `eval_1` and
   multi-lane `eval_4` / `eval_2` execute identical IEEE-754 rounding operations on every host
   (`0-ULP` tile-boundary and remainder-lane parity). $\square$

## Holomorphic Open-Mapping Interior Skipping

**Symbols:** `FloodFillWork` in `crates/fractal_engine/src/render/task/flood_fill.rs`;
`MarianiSilverWork` in `crates/fractal_engine/src/render/task/mariani_silver.rs`.

**Claim:** Let $P_c(z) = z^d + c$ ($d \ge 2$) be iterated from holomorphic initial states
$(z_0(\zeta), c(\zeta))$ of screen parameter $\zeta \in \mathbb{C}$ (for Mandelbrot, $z_0(\zeta) =
0, c(\zeta) = \zeta$; for Julia, $z_0(\zeta) = \zeta, c(\zeta) = c_0$). If a bounded Jordan domain
$D \subset \mathbb{C}$ has $\partial D \subset K = \{\zeta \in \mathbb{C} : \sup_{n \ge
1} |f_n(\zeta)| \le 2\}$ where $f_n(\zeta) = P_{c(\zeta)}^n(z_0(\zeta))$, then $D \subset K$.

**Proof:**

1. Because $P_c(z)$ is a polynomial in $(z, c)$ and $(z_0(\zeta), c(\zeta))$ are holomorphic
   polynomials in $\zeta$, every iterate $f_n : \mathbb{C} \to \mathbb{C}$ is an entire holomorphic
   function of $\zeta$ (with zero poles in $D$).

2. For $R = 2$ and $d \ge 2$ with $|c| \le 2$, $|z| > 2 \implies |z^d + c| \ge |z|^d - |c| > 2|z| -
   2 > |z|$, so $|f_N(\zeta)| > 2 \implies \lim_{n \to \infty} |f_n(\zeta)| = \infty$.

3. Suppose for contradiction that some interior point $\zeta^* \in D$ escapes ($\zeta^* \notin K$),
   while $\partial D \subset K$. Choose $N$ large enough that $|f_N(\zeta^*)| > 2$. Because $f_N$ is
   non-constant and holomorphic on $D$ and continuous on $\overline{D}$, the **Maximum Modulus
   Principle** (a direct corollary of the **Open Mapping Theorem**) gives:

   $$
   2 < |f_N(\zeta^*)| \le \sup_{\zeta \in \overline{D}} |f_N(\zeta)| = \max_{\zeta \in \partial D}
   |f_N(\zeta)| \le 2,
   $$

   a contradiction. Hence $D \subset K$: the filled set $K$ contains no enclosed escaping holes
   (equivalently, $\mathbb{C} \setminus K$ is connected).

4. On a discrete pixel grid:
   - `FloodFillWork` seeds the grid perimeter and expands an **8-connected** escaping frontier; by
     discrete Jordan duality on $\mathbb{Z}^2$, any connected component of unvisited cells is
     4-connected and completely surrounded by an 8-connected boundary of non-escaping cells (up to
     sub-grid filaments thinner than one pixel step).
   - `MarianiSilverWork` traces the full 1-pixel border of rectangles $> 2 \times 2$; when all
     border cells share identical interior color, filling the interior skips redundant interior
     orbits under uniform interior coloring.

5. **Failure on non-holomorphic or meromorphic maps:** Folding maps involving $|x|$, $|y|$, or
   $\bar{z}$ (`Burning Ship`, `Tricorn`, `Celtic`) are non-holomorphic and admit interior escape
   lakes surrounded by trapped rings; rational `Newton` maps $z - p(z)/p'(z)$ have poles at critical
   points $p'(z) = 0$ inside $D$, violating holomorphicity on $D$. Both classes **must** force
   `Scanline`. $\square$
