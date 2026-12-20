import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { NO_CURSOR_COORD } from "./frame_api.ts";
import { OverlayRenderer } from "./overlay_renderer.ts";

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
  void it("renders completions, discrete split rects, and cursor rings in halo-before-core order with DPI scaling", () => {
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

    assert.equal(cursorHalo.strokeStyle, "rgb(0 0 0 / 75%)");
    assert.equal(cursorHalo.lineWidth, 4);
    assert.deepEqual(cursorHalo.ops, ["M(31,11)", "A(21,11,10)"]);

    assert.equal(cursorRing.strokeStyle, "rgb(255 255 255 / 95%)");
    assert.equal(cursorRing.lineWidth, 2);
    assert.equal(context.globalAlpha, 1);
  });

  void it("fades split and completion batches over 550ms and clears the overlay exactly once when empty", () => {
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
  });

  void it("discards previous split and completion batches when renderId advances", () => {
    const { renderer, context } = createHarness(100, 100, 1);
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
        workers: new Uint32Array([0, 1, 4, 4, 0, 0, 100, 100]),
        splits: new Uint32Array(0),
        completed: new Uint32Array(0),
      },
      120,
    );

    assert.equal(renderer.render(120, 100, 100), false);
    assert.equal(context.fills.length, 0);
    assert.equal(context.strokes.length, 2);
  });

  void it("respects indicator toggles, resize dirty checks, and explicit clear", () => {
    const { renderer, context } = createHarness(100, 100, 1);
    assert.equal(renderer.resize(100, 100, 1), false);
    assert.equal(renderer.resize(100, 100, 2), true);
    assert.equal(renderer.resize(160, 90, 2), true);

    renderer.updateTelemetry(
      {
        renderId: 5,
        workers: new Uint32Array([0, 1, 1, 1, 0, 0, 80, 45]),
        splits: new Uint32Array([0, 0, 0, 10, 10]),
        completed: new Uint32Array([0, 0, 0, 20, 20]),
      },
      50,
    );
    assert.equal(renderer.render(50, 80, 45), true);

    context.fills.length = 0;
    renderer.setIndicators({
      renderIndicator: true,
      splitIndicator: false,
      completionIndicator: true,
    });
    assert.equal(renderer.render(55, 80, 45), true);
    assert.equal(context.fills.length, 1);

    context.clearCalls.length = 0;
    renderer.setIndicators({
      renderIndicator: false,
      splitIndicator: false,
      completionIndicator: false,
    });
    assert.equal(renderer.render(60, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);

    renderer.setIndicators({
      renderIndicator: true,
      splitIndicator: true,
      completionIndicator: true,
    });
    assert.equal(renderer.render(65, 80, 45), true);

    context.clearCalls.length = 0;
    renderer.clear();
    assert.equal(renderer.render(70, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);
    assert.equal(renderer.render(80, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);
  });
});
