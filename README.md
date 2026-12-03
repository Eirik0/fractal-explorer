# Fractal Explorer

A multithreaded Mandelbrot and Julia set explorer with a Rust + Axum rendering server and a zero-dependency TypeScript web UI.

## Overview

`fractal_explorer` renders escape-time fractals across a bounded worker pool and streams progressive RGBA frames over a local
`WebSocket` (`127.0.0.1:3000`) to an `OffscreenCanvas` inside a Web Worker:

- **Configurable 12-pass progressive refinement:** Supports `64x64`, `16x16`, `8x8`, `4x4`, and `2x2` subsampling
  (`1/4096`–`1/4`) plus `1x1` through `64x64` supersampling (`1x`–`4096x`), defaulting to `1/4096`–`64x` with opt-in `256x`,
  `1024x`, and `4096x`.
- **Lock-free parallel rendering & work stealing:** Partitions `SafeImage` (`Box<[AtomicU32]>`) into disjoint rectangular views
  and dynamically splits the active worker with the most remaining samples.
- **Fast interior detection & skipping:** Combines analytical Mandelbrot cardioid/period-2 bulb checks and Brent's cycle
  detection with selectable render strategies (`Flood Fill (Breadth-First)`, `Flood Fill (Depth-First)`,
  `Mariani-Silver (Quadtree)`, and `Scanline`).
- **Responsive browser frontend:** Uses Pointer Events with pointer capture for panning, cursor-centered wheel zooming,
  optional native HiDPI (`devicePixelRatio`) rendering, and live settings for fractal parameters, thread count, iterations, UI
  theme, and cyclic RGB color palettes.

## Prerequisites

- **Rust:** Stable toolchain plus pinned nightly `rustfmt` (`rustup toolchain install nightly-2026-12-03 --component rustfmt`)
- **Node.js (>= 22.18 / 26 LTS) & npm:** For Vite UI bundling and native TypeScript frontend/HTML/CSS/spelling linters
- **Python 3.15+:** For process launchers and Python/TOML/Markdown tooling (`.venv` is created automatically by `make`)
- **GNU Make:** Entry point for building, running, formatting, and verification

## Quick Start

```sh
# Build the embedded production binary and open http://127.0.0.1:3000 in your browser
make run-server-release

# Run the debug Rust backend alongside the Vite dev server with HMR (http://127.0.0.1:5173)
make run-server-dev
```

## Controls

- **Pan:** Primary-button drag (or touch drag) on the canvas.
- **Zoom:** Scroll wheel over the canvas (zooms centered on the pointer).
- **Reset View (`↺`, `R`, or `Home`):** Recenter and reset the viewport to its default bounds.
- **Settings (`⚙`):**
  - **General:** Panel theme (opacity, background/text colors) and display (native HiDPI pixel toggle).
  - **Fractal:** Switch between Mandelbrot and Julia (`cx`, `cy`).
  - **Render:** Strategy (`Flood Fill (Breadth-First)`, `Flood Fill (Depth-First)`, `Mariani-Silver (Quadtree)`, or
    `Scanline`), maximum iterations (`1` to `1,000,000`), per-pass sampling toggles (`1/4096` through `4096x`), and active
    worker thread count.
  - **Overlay:** Render, work-stealing split, and section completion indicator toggles.
  - **Colors:** Add, edit, or remove cyclic RGB color stops and per-stop interpolation steps.

## Make Targets

| Target                      | Description                                                                                       |
| :-------------------------- | :------------------------------------------------------------------------------------------------ |
| `make run-server-release`   | Build the UI + release Rust binary with embedded assets and launch in browser                     |
| `make run-server-dev`       | Build the debug Rust binary, start Vite with HMR, and launch in browser                           |
| `make build-server-release` | Compile the production UI bundle and release Rust server binary                                   |
| `make build-server-dev`     | Compile the debug Rust server binary                                                              |
| `make install`              | Install locked Node.js (`npm ci`), Python (`.venv`), and Cargo (`.cargo-tools`) dev tools         |
| `make check`                | Run all CI sync, spelling, format, type, lint, `cargo-deny`, test, and embed checks (`VERBOSE=1`) |
| `make check-embed`          | Build the production UI bundle, run the bundle smoke test, and verify Rust `embed-assets`         |
| `make fix`                  | Regenerate `ci.yaml` and auto-format/fix code, configs, HTML, CSS, and Markdown                   |
| `make clean`                | Remove Rust, Vite (`target/ui-dist`), and TypeScript build artifacts                              |
| `make clean-all`            | Run `make clean` and remove `.venv`, `node_modules`, and `.cargo-tools`                           |

## Repository Layout

- `fractal_explorer/` — Rust backend (`axum` HTTP/WebSocket server, binary `frame_encoder`, `CartesianSpace`, `fractals`,
  `Palette`, `SafeImage`, `ThreadWorker`, and progressive `Renderer`).
- `fractal-explorer-ui/` — TypeScript + CSS frontend (`OffscreenCanvas` Web Worker, binary `decodeFrame`, `OverlayRenderer`,
  `Viewport`, `mouse.controller.ts`, `keyboard.controller.ts`, and tabbed settings UI).
- `tools/ci/` — Declarative CI workflow compiler (`.github/ci.toml` -> `.github/workflows/ci.yaml`), PR change detector, and
  terminal gate evaluator.
- `tools/launcher/` — Standard-library Python supervisors for `dev` and `release` server lifecycle management.
- `tools/linters/` — Custom `oxlint` (`project/*`) and `html-validate` (`strict-html/*`) rules and unit tests.
- [`ROADMAP.md`](ROADMAP.md) — Sequenced 10-phase engineering and product roadmap across live numerical/bundler fixes,
  localhost security, workspace crates, `wasm32` GitHub Pages, dirty-tile + frame-ack streaming, `Oklab`/3D shading, BLA
  deep-zoom perturbation, Forward-Mode AD formula compilation, and co-located WebGPU acceleration.
