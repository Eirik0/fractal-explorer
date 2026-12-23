# TypeScript 7, `#private` Classes, Strict CSP DOM, & CSS/Accessibility

This guide covers TypeScript 7 compiler settings, ES2022 `#private` class layout, `S0`-generated
`*_api.ts` contracts, Worker/DOM capability isolation, and accessible CSS styling across
`fractal-explorer-ui/`.

## 1. Compiler Discipline, Naming, & Return Shapes

- **TypeScript 7 & Zero Non-Erasable Syntax:** Compile with composite `tsc -b` under
  `erasableSyntaxOnly: true`, `composite: true`, `declaration: true`, `emitDeclarationOnly: true`,
  and `isolatedDeclarations: true` (routing `.d.ts` and `.tsbuildinfo` cleanly under
  `target/ts-build/`), formatted at `100` columns / `2` spaces via `oxfmt`
  (`"embeddedLanguageFormatting": "off"`). Include explicit `.ts` extensions on relative imports and
  ban `enum`, `namespace`, and constructor parameter properties.
- **Casing, `undefined` Over `null`, & Named Return Records:**
  - Use `snake_case` file stems (`unicorn/filename-case`), `strictCamelCase` functions (including
    top-level function-valued `const` bindings), variables, parameters, and properties, word-cased
    `PascalCase` types (`Rgb`, `WebGpu`, `Canvas2D`), and `UPPER_CASE` primitive constants. Prefix
    unused parameters with `_` (or bare `_`).
  - Follow **Scope-Proportional Semantic Compression** (full canonical words at module, class,
    field, parameter, and wide-scope boundaries; compact `i`/`j`/algebraic names in `<= 15`-line
    tight loops and math kernels), enforced mechanically via single-tier `[naming]` in `tarski.toml`
    (`identifier-subword` on repo-owned declarations, `#private` fields, bindings, aliased
    imports/exports, directory segments outside `allowed_directories`, `.ts` stems, and repo-owned
    non-code filenames; `filename-reserved-test-segment` banning `_test`/`_tests` in non-test
    filenames) plus monotonic `[[naming.scoped]]` in `project.toml` banning
    `dir`/`dirs`/`directory`/`directories` -> `direction`/`directions` across
    `fractal-explorer-ui/src/**`. Standardize on `config`, `context`, `temp`, `error`, `message`,
    `buffer`, `source`, `destination`, `previous`, and `current`, keep `doc`/`docs` (documentation)
    distinct from `document`/`documents` (parsed files) and `seq` (monotonic counter) distinct from
    `sequence` (ordered collection), and add accurate domain morphology to
    `tools/dictionaries/*.txt` rather than dodging `.cspell.json` (`minWordLength: 3`) with awkward
    synonyms.
  - Prefer `undefined` over `null` (`unicorn/no-null`); wrap unavoidable DOM/Web API `null` returns
    immediately with `?? undefined`.
  - Return named `readonly` objects
    (`{ readonly r: number; readonly g: number; readonly b: number }`) instead of homogeneous
    positional tuples (`[number, number, number]`), and ban `>= 2` positional `boolean` parameters
    on `export` functions and public methods (`no-ambiguous-bool-params`; pass a named `readonly`
    options object instead), so callers cannot transpose channels, flags, or coordinate axes
    silently.
- **Arrow-Function Bodies:** Omit braces on single-expression value returns
  (`eslint/arrow-body-style: "as-needed"`) and wrap `void` side-effect callbacks in `{ ... }`
  (`typescript/no-confusing-void-expression` + `typescript/strict-void-return`).
- **Pure Production Assertions:** Keep every argument inside `assert(condition, "message")` free of
  side effects (`ts-no-side-effect-assert`), because `vite_config.ts` configures Vite 8's built-in
  Oxc minifier (`manualPureFunctions: ["assert"]`) to strip assertion calls completely from
  production bundles.

## 2. ES2022 `#private` Classes, Static Rules, & Stepdown

- **ES2022 `#private` Encapsulation (`ts-class-encapsulation`):**
  - Use native `#private` fields and methods for all class-internal state and helpers (never
    TypeScript `private` keywords or trailing `_*` mangling suffixes). `#private` enforces genuine
    runtime slot encapsulation and minifies safely under Vite 8's Oxc minifier without fragile
    property regexes.

  - **4-band `PropertyDefinition`s above `constructor()` & constructor-first methods:** Declare
    every public and `#private` field at the top of the class body before `constructor()` in 4
    monotonic bands (`public readonly` -> `#private readonly` -> `public` mutable -> `#private`
    mutable, including any `#private` `readonly` 1-statement method-forwarder callback such as
    `readonly #renderFrame = (): void => { this.#paintFrame(); };` — multi-statement arrow or
    function-expression class fields are banned), followed by `static` factory methods (if any) ->
    `constructor()` -> `public` methods -> `#private` methods (`ts-constructor-first`). That visual
    order matches JavaScript's `InitializeInstanceElements` execution order and keeps lifecycle
    state scannable at a glance:

    ```ts
    export class OverlayRenderer {
      readonly #context: OffscreenCanvasRenderingContext2D;

      readonly #drawTick = (): void => {
        this.#paintFrame();
      };

      #pendingFrameId: number | undefined;

      constructor(context: OffscreenCanvasRenderingContext2D) {
        this.#context = context;
      }

      public schedule(): void {
        this.#pendingFrameId ??= requestAnimationFrame(this.#drawTick);
      }

      #paintFrame(): void {
        this.#pendingFrameId = undefined;
        this.#context.clearRect(0, 0, 64, 64);
      }
    }
    ```

- **Ban `static` State & Prefer Module Functions:**
  - Ban `static` fields, `static {}` initialization blocks, and static-only classes
    (`typescript/no-extraneous-class` + `ts-class-encapsulation`).
  - Prefer `export type { Foo }` paired with plain exported module functions over `static` methods.
    Reserve `static` methods on stateful classes strictly for named factories paired with a
    `private constructor()` or helpers requiring direct `#private` brand/slot access.

- **Function-Boundary-Stopped TDZ Public-First, Call-DAG Stepdown, & `1`-Blank-Line Spacing:**
  - Place `export` items before module-private functions and function-valued `const` lambdas, except
    private constants or base classes evaluated eagerly at module load (stopping Temporal Dead Zone
    walks at nested function, method, and arrow boundaries so exported visitor/rule methods keep
    call-time helpers below). Within each visibility tier, place callers above their same-tier,
    same-receiver helpers (`this.#*`, `this.*`), including `constructor()` as a top-level caller
    into `#private` method Stepdown, and ban nested named `function` declarations inside production
    function or method bodies (`no-nested-named-fns`).
  - Separate functions, classes, methods, `constructor()`, multi-line type/interface/field
    declarations, and function-valued `const` lambdas or class fields with exact `1` blank line
    (`ts-declaration-spacing` + `oxfmt`), keeping consecutive 1-line constants, 1-line `type`
    aliases, and 1-line data fields compactly grouped.

## 3. Symmetric `*_api.ts` Contracts, Boundary Narrowing, & Worker Isolation

- **Pure `*_api.ts` Contract Files (`ts-pure-api-contract`):**
  - Emit `src/core_protocol/protocol_api.ts` and `src/core_worker/frame_api.ts` deterministically
    from Rust `#[serde]` DTOs and library `pub const` bounds via `tarski emit-contracts` (marked
    `linguist-generated=true`).
  - Keep `*_api.ts` files `100%` runtime-side-effect-free: allow only `import type` statements (or
    inline `import { type Foo }` specifiers), deep-`readonly` exported interfaces and type aliases,
    and exported primitive-literal `UPPER_CASE` constants. Callable interfaces (`RenderTransport`,
    Wasm `WebAssembly.Instance.exports` bridges matching Rust
    `#[unsafe(export_name = "strictCamelCase")]`) live in non-`*_api.ts` transport or bridge modules
    so pure data contracts stay distinct from callable handles while honoring `ts-identifier-case`.
  - Tag main-to-worker messages in `src/core_worker/worker_api.ts` with compact integer
    discriminants (`0..3`: `WORKER_INIT`, `WORKER_OVERLAY_RESIZE`, `WORKER_INDICATOR_SETTINGS`, and
    `WORKER_CLIENT_MESSAGE` wrapping `{ readonly payload: ClientMessage }`) and wrap `Worker` via
    `createWorkerRenderTransport(worker)` in `src/core_worker/worker_render_transport.ts` before
    `postMessage`, keeping `OffscreenCanvas` transfer types strictly out of pure `ESNext`
    `src/core_protocol/`.
- **12-Rule `no-unsafe-*`, Single-Point Transport Narrowing, & Multilayer `lib` Isolation:**
  - Enable all 12 type-aware `typescript/no-unsafe-*` rules across UI packages. Isolate zero-cost
    `unknown -> ServerMessage` / `WorkerMessage` JSON and `MessageEvent<unknown>` boundary narrowing
    strictly inside `src/core_worker/worker_transport.ts` (avoiding redundant JS schema-validator
    bundle weight on Rust-emitted payloads).
  - Fail fast on binary WebSocket messages
    (`if (!(event.data instanceof ArrayBuffer)) { throw new TypeError("expected binary frame"); }`)
    and verify `<select>` values via `options.find(...)` membership checks instead of unchecked `as`
    casts.
  - Enforce a diamond composite `tsc -b` DAG with strict `lib` isolation: pure `ESNext`
    `src/core_protocol/` <- `DOM` `src/core_dom/` (communicating solely through `RenderTransport`)
    and `WebWorker` `src/core_worker/` (`"lib": ["WebWorker", "ESNext"]`, `no-restricted-globals`
    banning `document` and `window`) <- host Vite roots (`src/server/`).

## 4. Strict CSP DOM Builders, CSS Tokens, & Accessibility

- **Confined `*_dom.ts` Builders & `AbortController` Teardown:**
  - Confine `document.createElement` and `document.createElementNS` strictly to `*_dom.ts` builder
    modules. Raw HTML string sinks (`innerHTML`, `outerHTML`, `insertAdjacentHTML`), inline HTML
    `<script>` / `on*` attributes, inline `style` attributes or `element.style.cssText` writes, and
    untrusted dynamic URL sinks (`.href`, `.src`, `srcdoc`, `window.open`, `location`; enforced by
    `ts-safe-url-sink`) are banned under strict `script-src 'self'; style-src 'self'` CSP
    (`setProperty("--token", v)` is reserved strictly for dynamic CSS custom-property coordinates or
    gradients).
  - Register DOM, window, and Worker event listeners with `{ signal: this.#abort.signal }` and
    expose deterministic `dispose()` teardown via `AbortController`.
- **CSS Custom Properties, ARIA Sync, & User-Preference Media Queries:**
  - Centralize colors, spacing, radii, transitions, and named `--z-*` stacking tiers
    (`isolation: isolate`) on `:root` in `style.css` without `!important` overrides.
  - Synchronize ARIA attributes (`aria-expanded`, `aria-selected`, `aria-pressed`, `hidden`, roving
    `tabindex` on `tablist`/`tab`/`tabpanel`, and `Escape` focus return) in the exact same code path
    that toggles visual CSS classes, and scope global keyboard pan/zoom shortcuts so focused
    `<input>`, `<select>`, and `<button>` controls retain native keyboard behavior.
  - Honor `@media (prefers-reduced-motion: reduce)` (disabling decorative transitions and capping
    flash rates), `@media (prefers-reduced-transparency: reduce)` (overriding
    `--color-bg: var(--color-bg-base)` and `backdrop-filter: none` directly through CSS tokens
    without `!important`), and `@media (forced-colors: active)` (preserving visible `CanvasText` /
    `ButtonBorder` outlines on floating panels, swatches, and active tabs).
