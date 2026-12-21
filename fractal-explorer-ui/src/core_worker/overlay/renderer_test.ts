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

interface TextRecord {
  readonly text: string;
  readonly x: number;
  readonly y: number;
  readonly maxWidth: number | undefined;
  readonly fillStyle: string;
}

class FakeContext2D {
  public readonly clearCalls: [number, number, number, number][] = [];
  public readonly fills: FillRecord[] = [];
  public readonly strokes: StrokeRecord[] = [];
  public readonly texts: TextRecord[] = [];
  public globalAlpha = 1;
  public fillStyle = "#000000";
  public strokeStyle = "#000000";
  public lineWidth = 1;
  public lineCap = "butt";
  public font = "";
  public textBaseline = "alphabetic";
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

  public fillText(text: string, x: number, y: number, maxWidth?: number): void {
    this.texts.push({ text, x, y, maxWidth, fillStyle: this.fillStyle });
  }
}

interface FakeOverlayHarness {
  readonly renderer: OverlayRenderer;
  readonly context: FakeContext2D;
}

function indicators(overrides?: Partial<IndicatorSettings>): IndicatorSettings {
  return {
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
  void it("renders monochrome completions, discrete split rects, and cursor rings in halo-before-core order with DPI scaling", () => {
    const { renderer, context } = createHarness(200, 100, 2);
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
    assert.equal(context.fills.length, 1);
    assert.equal(context.strokes.length, 6);

    const completionFill = context.fills.at(0);
    const completionHalo = context.strokes.at(0);
    const completionBorder = context.strokes.at(1);
    const splitHalo = context.strokes.at(2);
    const splitCore = context.strokes.at(3);
    const cursorHalo = context.strokes.at(4);
    const cursorRing = context.strokes.at(5);
    assert.ok(
      completionFill
        && completionHalo
        && completionBorder
        && splitHalo
        && splitCore
        && cursorHalo
        && cursorRing,
    );

    assert.equal(completionFill.fillStyle, "rgb(255 255 255)");
    assert.equal(completionFill.globalAlpha, 0.22);
    assert.deepEqual(completionFill.ops, ["R(0,0,100,50)", "R(198,0,2,50)"]);

    assert.equal(completionHalo.strokeStyle, "rgb(0 0 0)");
    assert.equal(completionHalo.lineWidth, 4);
    assert.deepEqual(completionHalo.ops, ["R(2,2,96,46)", "R(198,2,2,46)"]);

    assert.equal(completionBorder.strokeStyle, "rgb(255 255 255)");
    assert.equal(completionBorder.lineWidth, 2);
    assert.ok(completionBorder.globalAlpha > completionHalo.globalAlpha);

    assert.equal(splitHalo.strokeStyle, "rgb(0 0 0)");
    assert.equal(splitHalo.lineWidth, 6);
    assert.deepEqual(splitHalo.ops, ["R(3,3,94,44)", "R(103,3,94,44)"]);

    assert.equal(splitCore.strokeStyle, "rgb(255 255 255)");
    assert.equal(splitCore.lineWidth, 2.5);
    assert.ok(splitCore.globalAlpha > splitHalo.globalAlpha);

    assert.equal(cursorHalo.strokeStyle, "rgb(0 0 0)");
    assert.equal(cursorHalo.lineWidth, 4);
    assert.equal(cursorHalo.globalAlpha, 0.75);
    assert.deepEqual(cursorHalo.ops, ["M(31,11)", "A(21,11,10)"]);

    assert.equal(cursorRing.strokeStyle, "rgb(255 255 255)");
    assert.equal(cursorRing.lineWidth, 2);
    assert.equal(cursorRing.globalAlpha, 0.95);
    assert.equal(context.globalAlpha, 1);
  });

  void it("renders active regions with auto-hiding T# · Pass corner badges and By Thread / By Pass colors", () => {
    const { renderer, context } = createHarness(200, 100, 1);
    const largePacked = (6 << 16) | 2;
    const narrowPacked = (0 << 16) | 12;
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
          // Narrow 70x40 region: "T12 · 1/4096" needs ~89 px so badge must auto-hide cleanly.
          narrowPacked,
          2,
          110,
          10,
          100,
          0,
          70,
          40,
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
    assert.equal(context.texts.length, 1);
    const threadBadge = context.texts.at(0);
    assert.ok(threadBadge);
    assert.equal(threadBadge.text, "T2 · 4x");
    assert.ok(threadBadge.maxWidth !== undefined && threadBadge.maxWidth > 0);
    assert.equal(threadBadge.fillStyle, resolveOverlayStyle(largePacked, OVERLAY_COLOR_THREAD));
    assert.ok(
      context.strokes.some(
        stroke => stroke.strokeStyle === resolveOverlayStyle(tinyPacked, OVERLAY_COLOR_THREAD),
      ),
    );

    context.texts.length = 0;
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
    const passBadge = context.texts.at(0);
    assert.ok(passBadge);
    assert.equal(passBadge.fillStyle, resolveOverlayStyle(largePacked, OVERLAY_COLOR_PASS));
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
      // Each of the 4 stroked layers (completions, splits, trails, cursors) emits halo -> core
      // per active style (2 styles * 4 layers * 2 strokes = 16 strokes) and excludes NO_CURSOR_COORD.
      assert.equal(context.strokes.length, 16);
      for (let i = 0; i < context.strokes.length; i += 2) {
        assert.equal(context.strokes[i]?.strokeStyle, "rgb(0 0 0)");
        assert.notEqual(context.strokes[i + 1]?.strokeStyle, styleExcluded);
      }
      const coreStyles = new Set(
        context.strokes.filter((_, idx) => idx % 2 === 1).map(s => s.strokeStyle),
      );
      assert.ok(coreStyles.has(styleA) && coreStyles.has(styleB));
      assert.equal(coreStyles.has(styleExcluded), false);
    }
  });

  void it("draws tapered cursor trails, breaks on scanline wraps and task_id changes, and honors fadeDurationMs", () => {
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
    // Only the continuous (10,10)->(20,10) segment should draw (halo + core = 2 strokes);
    // the scanline wrap (20,10)->(2,11) must not slash back across the region.
    assert.equal(context.strokes.length, 2);
    assert.deepEqual(context.strokes[0]?.ops, ["M(10.5,10.5)", "L(20.5,10.5)"]);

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
    assert.equal(context.strokes.length, 2);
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
    const coreStrokes = context.strokes.filter((_, idx) => idx % 2 === 1);
    assert.deepEqual(
      coreStrokes.map(stroke => ({ style: stroke.strokeStyle, ops: stroke.ops })),
      [
        { style: style0, ops: ["M(10.5,10.5)", "L(20.5,10.5)"] },
        { style: style1, ops: ["M(30.5,20.5)", "L(40.5,20.5)"] },
      ],
    );
  });

  void it("batches multi-worker trails into bounded quantized stroke bands instead of per-segment calls", () => {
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

    // Record 24 continuous steps for 4 workers (92 segments -> would be 184 strokes unbatched).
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
    // Bounded to at most 8 quantized bands * 2 (halo + core) = 16 strokes in Monochrome.
    assert.ok(context.strokes.length >= 2 && context.strokes.length <= 16);
  });

  void it("respects custom fadeDurationMs including 0ms instant mode and clears once when empty", () => {
    const { renderer, context } = createHarness(100, 100, 1);
    renderer.updateTelemetry(
      {
        renderId: 3,
        workers: new Uint32Array(0),
        splits: new Uint32Array([0, 0, 10, 50, 40]),
        completed: new Uint32Array([0, 0, 0, 50, 50]),
      },
      100,
    );

    assert.equal(renderer.render(375, 100, 100), true);
    const midFillAlpha = context.fills.at(0)?.globalAlpha ?? 0;
    const midSplitAlpha = context.strokes.at(3)?.globalAlpha ?? 0;
    assert.ok(midFillAlpha > 0 && midFillAlpha < 0.22);
    assert.ok(midSplitAlpha > 0 && midSplitAlpha < 0.9);

    context.clearCalls.length = 0;
    context.fills.length = 0;
    context.strokes.length = 0;

    assert.equal(renderer.render(650, 100, 100), false);
    assert.equal(context.fills.length, 0);
    assert.equal(context.strokes.length, 0);
    assert.equal(context.clearCalls.length, 1);
    assert.equal(renderer.render(700, 100, 100), false);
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
      800,
    );
    assert.equal(renderer.render(800, 100, 100), false);
  });

  void it("discards previous batches on renderId change and respects resize, toggles, and clear", () => {
    const { renderer, context } = createHarness(100, 100, 1);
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
    assert.equal(renderer.render(135, 80, 45), true);

    context.clearCalls.length = 0;
    renderer.clear();
    assert.equal(renderer.render(140, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);
    assert.equal(renderer.render(150, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);
  });
});
