import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  DEFAULT_OVERLAY_FADE_MS,
  type IndicatorSettings,
  OVERLAY_COLOR_MONOCHROME,
  OVERLAY_COLOR_PASS,
  OVERLAY_COLOR_THREAD,
} from "../../core_protocol/transport_api.ts";
import { NO_CURSOR_COORD } from "../frame_api.ts";
import { resolveOverlayStyle } from "./palette.ts";
import { OverlayRenderer } from "./renderer.ts";

interface FillRecord {
  readonly fillStyle: string;
  readonly globalAlpha: number;
  readonly ops: readonly string[];
}

interface StrokeRecord {
  readonly strokeStyle: string;
  readonly lineWidth: number;
  readonly globalAlpha: number;
  readonly ops: readonly string[];
}

class FakeContext2D {
  public readonly clearCalls: [number, number, number, number][] = [];
  public readonly fills: FillRecord[] = [];
  public readonly strokes: StrokeRecord[] = [];
  public globalAlpha = 1;
  public fillStyle = "#000000";
  public strokeStyle = "#000000";
  public lineWidth = 1;
  public lineCap = "butt";
  #currentPathOps: string[] = [];

  public clearRect(x: number, y: number, width: number, height: number): void {
    this.clearCalls.push([x, y, width, height]);
  }

  public beginPath(): void {
    this.#currentPathOps = [];
  }

  public moveTo(x: number, y: number): void {
    this.#currentPathOps.push(`M(${x.toString()},${y.toString()})`);
  }

  public lineTo(x: number, y: number): void {
    this.#currentPathOps.push(`L(${x.toString()},${y.toString()})`);
  }

  public rect(x: number, y: number, width: number, height: number): void {
    this.#currentPathOps.push(
      `R(${x.toString()},${y.toString()},${width.toString()},${height.toString()})`,
    );
  }

  public arc(x: number, y: number, radius: number): void {
    this.#currentPathOps.push(`A(${x.toString()},${y.toString()},${radius.toString()})`);
  }

  public fill(): void {
    this.fills.push({
      fillStyle: this.fillStyle,
      globalAlpha: this.globalAlpha,
      ops: [...this.#currentPathOps],
    });
  }

  public stroke(): void {
    this.strokes.push({
      strokeStyle: this.strokeStyle,
      lineWidth: this.lineWidth,
      globalAlpha: this.globalAlpha,
      ops: [...this.#currentPathOps],
    });
  }
}

interface FakeOverlayHarness {
  readonly renderer: OverlayRenderer;
  readonly context: FakeContext2D;
}

function indicators(overrides?: Partial<IndicatorSettings>): IndicatorSettings {
  return {
    highContrast: false,
    renderIndicator: true,
    cursorTrails: false,
    activeRegions: false,
    splitIndicator: true,
    completionIndicator: true,
    colorMode: OVERLAY_COLOR_MONOCHROME,
    fadeDurationMs: DEFAULT_OVERLAY_FADE_MS,
    ...overrides,
  };
}

function createHarness(width = 200, height = 100, pixelRatio = 2): FakeOverlayHarness {
  const context = new FakeContext2D();
  const canvas = {
    width,
    height,
    getContext(kind: string): FakeContext2D | undefined {
      return kind === "2d" ? context : undefined;
    },
  } as unknown as OffscreenCanvas;

  return {
    renderer: new OverlayRenderer(canvas, pixelRatio),
    context,
  };
}

void describe("OverlayRenderer", () => {
  void it("starts with all overlays disabled by default and skips canvas work until opted in", () => {
    const { renderer, context } = createHarness(200, 100, 2);
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 10, 5, 0, 0, 50, 50]),
        splits: new Uint32Array([0, 0, 0, 50, 25]),
        completed: new Uint32Array([0, 0, 0, 50, 25]),
      },
      1000,
    );

    assert.equal(renderer.render(1000, 100, 50), false);
    assert.equal(context.clearCalls.length, 0);
    assert.equal(context.fills.length, 0);
    assert.equal(context.strokes.length, 0);
  });

  void it("renders halo-free 1 CSS px flush-snapped boxes, thin-rect fills, and cursor rings with DPI scaling", () => {
    const { renderer, context } = createHarness(200, 100, 2);
    renderer.setIndicators(indicators());
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([
          0,
          1,
          10,
          5,
          0,
          0,
          50,
          50,
          1,
          2,
          NO_CURSOR_COORD,
          NO_CURSOR_COORD,
          50,
          0,
          50,
          50,
        ]),
        splits: new Uint32Array([0, 0, 0, 50, 25, 1, 50, 0, 50, 25]),
        completed: new Uint32Array([0, 0, 0, 50, 25, 1, 99, 0, 1, 25]),
      },
      1000,
    );

    const keepAnimating = renderer.render(1000, 100, 50);
    assert.equal(keepAnimating, true);
    assert.equal(context.clearCalls.length, 1);
    // 2 fills: completion translucent fill (both rects) + thin 2x50 completion border fill fallback.
    assert.equal(context.fills.length, 2);
    // 3 strokes: completion border + split border + halo-free 3.5 CSS px cursor ring.
    assert.equal(context.strokes.length, 3);

    const completionFill = context.fills.at(0);
    const completionThinBorder = context.fills.at(1);
    const completionBorder = context.strokes.at(0);
    const splitBorder = context.strokes.at(1);
    const cursorRing = context.strokes.at(2);
    assert.ok(
      completionFill && completionThinBorder && completionBorder && splitBorder && cursorRing,
    );

    assert.equal(completionFill.fillStyle, "rgb(255 255 255)");
    assert.equal(completionFill.globalAlpha, 0.22);
    assert.deepEqual(completionFill.ops, ["R(0,0,100,50)", "R(198,0,2,50)"]);

    // 1 CSS px at dpr = 2 -> strokeWidth = 2 backing px; [0,100)x[0,50) insets by 1 to R(1,1,98,48).
    assert.equal(completionBorder.strokeStyle, "rgb(255 255 255)");
    assert.equal(completionBorder.lineWidth, 2);
    assert.equal(completionBorder.globalAlpha, 0.8);
    assert.deepEqual(completionBorder.ops, ["R(1,1,98,48)"]);

    // 2px-wide strip [198,200)x[0,50) is narrower than 2 * strokeWidth (4), so border fills flush.
    assert.equal(completionThinBorder.fillStyle, "rgb(255 255 255)");
    assert.equal(completionThinBorder.globalAlpha, 0.8);
    assert.deepEqual(completionThinBorder.ops, ["R(198,0,2,50)"]);

    // Adjacent split children [0,100) and [100,200) touch pixel-for-pixel at x = 100 with zero gap.
    assert.equal(splitBorder.strokeStyle, "rgb(255 255 255)");
    assert.equal(splitBorder.lineWidth, 2);
    assert.equal(splitBorder.globalAlpha, 0.95);
    assert.deepEqual(splitBorder.ops, ["R(1,1,98,48)", "R(101,1,98,48)"]);

    // 3.5 CSS px cursor ring at dpr = 2 -> radius = 7 backing px around (21, 11), halo-free.
    assert.equal(cursorRing.strokeStyle, "rgb(255 255 255)");
    assert.equal(cursorRing.lineWidth, 2);
    assert.equal(cursorRing.globalAlpha, 0.95);
    assert.deepEqual(cursorRing.ops, ["M(28,11)", "A(21,11,7)"]);
    assert.equal(context.globalAlpha, 1);
  });

  void it("adds strictly inward dark inner borders on boxes >= 4 CSS px and 3x dark backdrops on trails and cursors in High Contrast mode", () => {
    const { renderer, context } = createHarness(200, 100, 2);
    renderer.setIndicators(
      indicators({
        highContrast: true,
        renderIndicator: true,
        cursorTrails: true,
        activeRegions: true,
        splitIndicator: true,
        completionIndicator: true,
        fadeDurationMs: 1_000,
      }),
    );

    // Worker 0 moves (10,5)->(20,5) inside a [0,50)x[0,50) active tile (100x100 backing px).
    // Completions cover a large tile [0,50)x[0,25) (100x50), a narrow sliver [90,93)x[0,25) (6x50,
    // < 4*w = 8 so inner border is skipped), and a thin strip [99,100)x[0,25) (2x50, < 2*w = 4).
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 10, 5, 0, 0, 50, 50]),
        splits: new Uint32Array([0, 0, 0, 50, 25]),
        completed: new Uint32Array([0, 0, 0, 50, 25, 0, 90, 0, 3, 25, 0, 99, 0, 1, 25]),
      },
      1_000,
    );
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 20, 5, 0, 0, 50, 50]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      1_500,
    );

    // At t = 1500, t = 1000 batches are halfway through 1000 ms (quadratic fade = 0.5^2 = 0.25).
    assert.equal(renderer.render(1_500, 100, 50), true);
    // 2 fills: completion translucent fill + thin 2x50 strip border fill (at 1.0 * 0.25 = 0.25).
    assert.equal(context.fills.length, 2);
    assert.deepEqual(context.fills[1], {
      fillStyle: "rgb(255 255 255)",
      globalAlpha: 0.25,
      ops: ["R(198,0,2,50)"],
    });

    // 10 strokes: completion (outer + inner, skipping 6x50 sliver), active region, split, trail, cursor.
    assert.deepEqual(context.strokes, [
      {
        strokeStyle: "rgb(255 255 255)",
        lineWidth: 2,
        globalAlpha: 0.25,
        ops: ["R(1,1,98,48)", "R(181,1,4,48)"],
      },
      { strokeStyle: "rgb(0 0 0)", lineWidth: 2, globalAlpha: 0.2, ops: ["R(3,3,94,44)"] },
      { strokeStyle: "rgb(255 255 255)", lineWidth: 2, globalAlpha: 1, ops: ["R(1,1,98,98)"] },
      { strokeStyle: "rgb(0 0 0)", lineWidth: 2, globalAlpha: 0.8, ops: ["R(3,3,94,94)"] },
      { strokeStyle: "rgb(255 255 255)", lineWidth: 2, globalAlpha: 0.25, ops: ["R(1,1,98,48)"] },
      { strokeStyle: "rgb(0 0 0)", lineWidth: 2, globalAlpha: 0.2, ops: ["R(3,3,94,44)"] },
      { strokeStyle: "rgb(0 0 0)", lineWidth: 6, globalAlpha: 0.8, ops: ["M(21,11)", "L(41,11)"] },
      {
        strokeStyle: "rgb(255 255 255)",
        lineWidth: 2,
        globalAlpha: 1,
        ops: ["M(21,11)", "L(41,11)"],
      },
      {
        strokeStyle: "rgb(0 0 0)",
        lineWidth: 6,
        globalAlpha: 0.8,
        ops: ["M(48,11)", "A(41,11,7)"],
      },
      {
        strokeStyle: "rgb(255 255 255)",
        lineWidth: 2,
        globalAlpha: 1,
        ops: ["M(48,11)", "A(41,11,7)"],
      },
    ]);
  });

  void it("renders active regions as clean half-pixel-snapped 1 CSS px boxes without text badges under By Thread and By Pass", () => {
    const { renderer, context } = createHarness(200, 100, 1);
    const largePacked = (6 << 16) | 2;
    const tinyPacked = (5 << 16) | 3;

    renderer.setIndicators(
      indicators({
        renderIndicator: false,
        activeRegions: true,
        splitIndicator: false,
        completionIndicator: false,
        colorMode: OVERLAY_COLOR_THREAD,
      }),
    );
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([
          largePacked,
          1,
          10,
          10,
          0,
          0,
          100,
          50,
          tinyPacked,
          3,
          180,
          10,
          170,
          0,
          20,
          15,
        ]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      100,
    );

    assert.equal(renderer.render(100, 200, 100), false);
    assert.equal(context.fills.length, 0);
    assert.equal(context.strokes.length, 2);
    assert.deepEqual(context.strokes[0], {
      strokeStyle: resolveOverlayStyle(largePacked, OVERLAY_COLOR_THREAD),
      lineWidth: 1,
      globalAlpha: 0.75,
      ops: ["R(0.5,0.5,99,49)"],
    });
    assert.deepEqual(context.strokes[1], {
      strokeStyle: resolveOverlayStyle(tinyPacked, OVERLAY_COLOR_THREAD),
      lineWidth: 1,
      globalAlpha: 0.75,
      ops: ["R(170.5,0.5,19,14)"],
    });

    context.strokes.length = 0;
    renderer.setIndicators(
      indicators({
        renderIndicator: false,
        activeRegions: true,
        splitIndicator: false,
        completionIndicator: false,
        colorMode: OVERLAY_COLOR_PASS,
      }),
    );
    assert.equal(renderer.render(100, 200, 100), false);
    const passStroke = context.strokes.at(0);
    assert.ok(passStroke);
    assert.equal(passStroke.strokeStyle, resolveOverlayStyle(largePacked, OVERLAY_COLOR_PASS));
  });

  void it("buckets completions, splits, trails, and cursors per style under By Thread and By Pass while skipping NO_CURSOR_COORD", () => {
    const workerA = (5 << 16) | 0;
    const workerB = (7 << 16) | 1;
    const workerNoCursor = (6 << 16) | 2;

    for (const colorMode of [OVERLAY_COLOR_THREAD, OVERLAY_COLOR_PASS] as const) {
      const { renderer, context } = createHarness(200, 100, 1);
      renderer.setIndicators(
        indicators({
          renderIndicator: true,
          cursorTrails: true,
          activeRegions: false,
          splitIndicator: true,
          completionIndicator: true,
          colorMode,
          fadeDurationMs: 1_000,
        }),
      );
      const styleA = resolveOverlayStyle(workerA, colorMode);
      const styleB = resolveOverlayStyle(workerB, colorMode);
      const styleExcluded = resolveOverlayStyle(workerNoCursor, colorMode);

      renderer.updateTelemetry(
        {
          renderId: 1,
          workers: new Uint32Array([
            workerA,
            1,
            10,
            10,
            0,
            0,
            100,
            100,
            workerB,
            2,
            110,
            10,
            100,
            0,
            100,
            100,
            workerNoCursor,
            3,
            NO_CURSOR_COORD,
            NO_CURSOR_COORD,
            0,
            0,
            50,
            50,
          ]),
          splits: new Uint32Array([workerA, 0, 0, 100, 100, workerB, 100, 0, 100, 100]),
          completed: new Uint32Array([workerA, 0, 0, 50, 50, workerB, 100, 0, 50, 50]),
        },
        100,
      );
      renderer.updateTelemetry(
        {
          renderId: 1,
          workers: new Uint32Array([
            workerA,
            1,
            20,
            10,
            0,
            0,
            100,
            100,
            workerB,
            2,
            120,
            10,
            100,
            0,
            100,
            100,
            workerNoCursor,
            3,
            NO_CURSOR_COORD,
            NO_CURSOR_COORD,
            0,
            0,
            50,
            50,
          ]),
          splits: new Uint32Array(0),
          completed: new Uint32Array(0),
        },
        150,
      );

      assert.equal(renderer.render(150, 200, 100), true);
      assert.deepEqual(
        context.fills.map(fill => fill.fillStyle),
        [styleA, styleB],
      );
      // Completions (2), splits (2), trails (2), and halo-free cursors (2) -> 8 strokes.
      assert.equal(context.strokes.length, 8);
      const renderedStyles = new Set(context.strokes.map(s => s.strokeStyle));
      assert.ok(renderedStyles.has(styleA) && renderedStyles.has(styleB));
      assert.equal(renderedStyles.has(styleExcluded), false);
      assert.equal(renderedStyles.has("rgb(0 0 0)"), false);
    }
  });

  void it("draws constant 1 CSS px alpha-fading cursor trails, breaks on scanline wraps and task_id changes, and honors fadeDurationMs", () => {
    const { renderer, context } = createHarness(100, 100, 1);
    renderer.setIndicators(
      indicators({
        renderIndicator: false,
        cursorTrails: true,
        splitIndicator: false,
        completionIndicator: false,
        fadeDurationMs: 1000,
      }),
    );

    // Move along row 10: (10,10) -> (20,10), then scanline wrap to (2,11).
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 10, 10, 0, 0, 100, 100]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      100,
    );
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 20, 10, 0, 0, 100, 100]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      150,
    );
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([0, 1, 2, 11, 0, 0, 100, 100]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      200,
    );

    assert.equal(renderer.render(200, 100, 100), true);
    // Only the continuous (10,10)->(20,10) segment draws (single 1 px stroke, no halo);
    // the scanline wrap (20,10)->(2,11) must not slash back across the region.
    assert.equal(context.strokes.length, 1);
    const trailStroke = context.strokes.at(0);
    assert.ok(trailStroke);
    assert.equal(trailStroke.lineWidth, 1);
    assert.deepEqual(trailStroke.ops, ["M(10.5,10.5)", "L(20.5,10.5)"]);

    // Changing task_id keeps older segments fading smoothly without connecting across regions.
    context.strokes.length = 0;
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([0, 2, 90, 90, 50, 50, 50, 50]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      250,
    );
    assert.equal(renderer.render(250, 100, 100), true);
    assert.equal(context.strokes.length, 1);
    const strokeAfterSteal = context.strokes.at(0);
    assert.ok(strokeAfterSteal);
    assert.deepEqual(strokeAfterSteal.ops, ["M(10.5,10.5)", "L(20.5,10.5)"]);

    // Once the old (10,10)->(20,10) segment expires at t = 1150 (150 + 1000), only the 1-sample
    // anchor (90,90)@250 remains: render clears once and stops rAF immediately (false).
    context.strokes.length = 0;
    context.clearCalls.length = 0;
    assert.equal(renderer.render(1150, 100, 100), false);
    assert.equal(context.strokes.length, 0);
    assert.equal(context.clearCalls.length, 1);
    assert.equal(renderer.render(1200, 100, 100), false);
    assert.equal(context.clearCalls.length, 1);
  });

  void it("stops rAF on 1-sample rings and preserves per-pass trail colors across By Pass transitions", () => {
    const { renderer, context } = createHarness(100, 100, 1);
    const pass0 = (0 << 16) | 1;
    const pass1 = (1 << 16) | 1;
    const style0 = resolveOverlayStyle(pass0, OVERLAY_COLOR_PASS);
    const style1 = resolveOverlayStyle(pass1, OVERLAY_COLOR_PASS);
    assert.notEqual(style0, style1);

    renderer.setIndicators(
      indicators({
        renderIndicator: false,
        cursorTrails: true,
        splitIndicator: false,
        completionIndicator: false,
        colorMode: OVERLAY_COLOR_PASS,
        fadeDurationMs: 1_000,
      }),
    );

    // A 1-sample anchor ring has zero drawable segments and must not spin rAF or clearRect.
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([pass0, 1, 10, 10, 0, 0, 100, 100]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      100,
    );
    assert.equal(renderer.render(100, 100, 100), false);
    assert.equal(context.strokes.length, 0);
    assert.equal(context.clearCalls.length, 0);

    // Advance in pass 0 -> (20, 10), then transition to pass 1 -> (30, 20) -> (40, 20).
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([pass0, 1, 20, 10, 0, 0, 100, 100]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      150,
    );
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 1, 30, 20, 0, 0, 100, 100]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      200,
    );
    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array([pass1, 1, 40, 20, 0, 0, 100, 100]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      250,
    );

    assert.equal(renderer.render(250, 100, 100), true);
    assert.deepEqual(
      context.strokes.map(stroke => ({ style: stroke.strokeStyle, ops: stroke.ops })),
      [
        { style: style0, ops: ["M(10.5,10.5)", "L(20.5,10.5)"] },
        { style: style1, ops: ["M(30.5,20.5)", "L(40.5,20.5)"] },
      ],
    );
  });

  void it("batches multi-worker trails into bounded 1 CSS px quantized stroke bands instead of per-segment calls", () => {
    const { renderer, context } = createHarness(200, 200, 1);
    renderer.setIndicators(
      indicators({
        renderIndicator: false,
        cursorTrails: true,
        splitIndicator: false,
        completionIndicator: false,
        fadeDurationMs: 1_000,
      }),
    );

    // Record 24 continuous steps for 4 workers (92 segments -> bounded to <= 8 single-stroke bands).
    for (let step = 0; step < 24; step += 1) {
      renderer.updateTelemetry(
        {
          renderId: 1,
          workers: new Uint32Array([
            0,
            1,
            step * 2,
            10,
            0,
            0,
            200,
            50,
            1,
            2,
            step * 2,
            60,
            0,
            50,
            200,
            50,
            2,
            3,
            step * 2,
            110,
            0,
            100,
            200,
            50,
            3,
            4,
            step * 2,
            160,
            0,
            150,
            200,
            50,
          ]),
          splits: new Uint32Array(0),
          completed: new Uint32Array(0),
        },
        step * 20,
      );
    }

    assert.equal(renderer.render(460, 200, 200), true);
    assert.ok(context.strokes.length >= 1 && context.strokes.length <= 8);
    assert.ok(context.strokes.every(stroke => stroke.lineWidth === 1));
  });

  void it("respects custom fadeDurationMs up to 4000ms including 0ms instant mode and clears once when empty", () => {
    const { renderer, context } = createHarness(100, 100, 1);
    renderer.setIndicators(indicators({ fadeDurationMs: 4_000 }));
    renderer.updateTelemetry(
      {
        renderId: 3,
        workers: new Uint32Array(0),
        splits: new Uint32Array([0, 0, 10, 50, 40]),
        completed: new Uint32Array([0, 0, 0, 50, 50]),
      },
      100,
    );

    assert.equal(renderer.render(2_100, 100, 100), true);
    const midFillAlpha = context.fills.at(0)?.globalAlpha ?? 0;
    const midSplitAlpha = context.strokes.at(1)?.globalAlpha ?? 0;
    assert.ok(midFillAlpha > 0 && midFillAlpha < 0.22);
    assert.ok(midSplitAlpha > 0 && midSplitAlpha < 0.95);

    context.clearCalls.length = 0;
    context.fills.length = 0;
    context.strokes.length = 0;

    assert.equal(renderer.render(4_100, 100, 100), false);
    assert.equal(context.fills.length, 0);
    assert.equal(context.strokes.length, 0);
    assert.equal(context.clearCalls.length, 1);
    assert.equal(renderer.render(4_200, 100, 100), false);
    assert.equal(context.clearCalls.length, 1);

    // 0ms fade duration suppresses all fade persistence and post-idle animation.
    renderer.setIndicators(indicators({ fadeDurationMs: 0 }));
    renderer.updateTelemetry(
      {
        renderId: 4,
        workers: new Uint32Array(0),
        splits: new Uint32Array([0, 0, 0, 50, 50]),
        completed: new Uint32Array([0, 0, 0, 50, 50]),
      },
      4_300,
    );
    assert.equal(renderer.render(4_300, 100, 100), false);
  });

  void it("discards previous batches on renderId change and clears disabled fade layers cleanly", () => {
    const { renderer, context } = createHarness(100, 100, 1);
    renderer.setIndicators(indicators());
    assert.equal(renderer.resize(100, 100, 1), false);
    assert.equal(renderer.resize(100, 100, 2), true);
    assert.equal(renderer.resize(160, 90, 2), true);

    renderer.updateTelemetry(
      {
        renderId: 1,
        workers: new Uint32Array(0),
        splits: new Uint32Array([0, 0, 0, 50, 50]),
        completed: new Uint32Array([0, 0, 0, 50, 50]),
      },
      100,
    );
    renderer.updateTelemetry(
      {
        renderId: 2,
        workers: new Uint32Array([0, 1, 4, 4, 0, 0, 80, 45]),
        splits: new Uint32Array([0, 0, 0, 10, 10]),
        completed: new Uint32Array([0, 0, 0, 20, 20]),
      },
      120,
    );
    assert.equal(renderer.render(120, 80, 45), true);

    // Disabling split/completion clears retained batches so re-enabling does not resurrect stale boxes.
    context.clearCalls.length = 0;
    renderer.setIndicators(
      indicators({
        renderIndicator: false,
        splitIndicator: false,
        completionIndicator: false,
      }),
    );
    assert.equal(renderer.render(130, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);

    renderer.setIndicators(indicators());
    assert.equal(renderer.render(135, 80, 45), false);

    context.clearCalls.length = 0;
    renderer.clear();
    assert.equal(renderer.render(140, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);
    assert.equal(renderer.render(150, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);
  });
});
