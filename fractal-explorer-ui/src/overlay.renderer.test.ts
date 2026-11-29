import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { OverlayRenderer } from "./overlay.renderer.ts";

interface StrokeRecord {
  readonly strokeStyle: string;
  readonly lineWidth: number;
  readonly globalAlpha: number;
  readonly ops: readonly string[];
}

class FakeContext2D {
  public globalAlpha = 1;
  public strokeStyle = "#000000";
  public lineWidth = 1;
  public readonly clearCalls: [number, number, number, number][] = [];
  public readonly strokes: StrokeRecord[] = [];
  private currentPathOps: string[] = [];

  public clearRect(x: number, y: number, width: number, height: number): void {
    this.clearCalls.push([x, y, width, height]);
  }

  public beginPath(): void {
    this.currentPathOps = [];
  }

  public moveTo(x: number, y: number): void {
    this.currentPathOps.push(`M(${x.toString()},${y.toString()})`);
  }

  public lineTo(x: number, y: number): void {
    this.currentPathOps.push(`L(${x.toString()},${y.toString()})`);
  }

  public arc(x: number, y: number, radius: number): void {
    this.currentPathOps.push(`A(${x.toString()},${y.toString()},${radius.toString()})`);
  }

  public stroke(): void {
    this.strokes.push({
      strokeStyle: this.strokeStyle,
      lineWidth: this.lineWidth,
      globalAlpha: this.globalAlpha,
      ops: [...this.currentPathOps],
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
  void it("renders split lines and cursor rings in halo-before-core order with DPI scaling", () => {
    const { renderer, context } = createHarness(200, 100, 2);
    renderer.updateTelemetry_(1, new Uint32Array([10, 5]), new Uint32Array([0, 0, 50, 25]), 1000);

    const keepAnimating = renderer.render_(1000, 100, 50);
    assert.equal(keepAnimating, true);
    assert.equal(context.clearCalls.length, 1);
    assert.equal(context.strokes.length, 4);

    const splitHalo = context.strokes.at(0);
    const splitCore = context.strokes.at(1);
    const cursorHalo = context.strokes.at(2);
    const cursorRing = context.strokes.at(3);
    assert.ok(splitHalo && splitCore && cursorHalo && cursorRing);

    assert.equal(splitHalo.strokeStyle, "rgb(0 0 0)");
    assert.equal(splitHalo.lineWidth, 6);
    assert.deepEqual(splitHalo.ops, ["M(0,0)", "L(100,50)"]);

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

  void it("fades split batches over 550ms and clears the overlay exactly once when empty", () => {
    const { renderer, context } = createHarness(100, 100, 1);
    renderer.updateTelemetry_(3, new Uint32Array(0), new Uint32Array([0, 10, 100, 10]), 100);

    assert.equal(renderer.render_(375, 100, 100), true);
    const midCoreAlpha = context.strokes.at(1)?.globalAlpha ?? 0;
    assert.ok(midCoreAlpha > 0 && midCoreAlpha < 0.9);

    context.clearCalls.length = 0;
    context.strokes.length = 0;

    assert.equal(renderer.render_(650, 100, 100), false);
    assert.equal(context.strokes.length, 0);
    assert.equal(context.clearCalls.length, 1);

    assert.equal(renderer.render_(700, 100, 100), false);
    assert.equal(context.clearCalls.length, 1);
  });

  void it("discards previous split batches when renderId advances", () => {
    const { renderer, context } = createHarness(100, 100, 1);
    renderer.updateTelemetry_(1, new Uint32Array(0), new Uint32Array([0, 0, 50, 50]), 100);
    renderer.updateTelemetry_(2, new Uint32Array([4, 4]), new Uint32Array(0), 120);

    assert.equal(renderer.render_(120, 100, 100), false);
    assert.equal(context.strokes.length, 2);
  });

  void it("respects indicator toggles, resize dirty checks, and explicit clear", () => {
    const { renderer, context } = createHarness(100, 100, 1);
    assert.equal(renderer.resize_(100, 100, 1), false);
    assert.equal(renderer.resize_(100, 100, 2), true);
    assert.equal(renderer.resize_(160, 90, 2), true);

    renderer.updateTelemetry_(5, new Uint32Array([1, 1]), new Uint32Array([0, 0, 10, 10]), 50);
    assert.equal(renderer.render_(50, 80, 45), true);

    context.clearCalls.length = 0;
    renderer.setIndicators_(false, false);
    assert.equal(renderer.render_(60, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);

    renderer.setIndicators_(true, true);
    assert.equal(renderer.render_(65, 80, 45), true);

    context.clearCalls.length = 0;
    renderer.clear_();
    assert.equal(renderer.render_(70, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);
    assert.equal(renderer.render_(80, 80, 45), false);
    assert.equal(context.clearCalls.length, 1);
  });
});
