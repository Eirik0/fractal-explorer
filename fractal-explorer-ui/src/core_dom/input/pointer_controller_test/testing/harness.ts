import assert from "node:assert/strict";

import {
  type AnchoredTransform,
  CLIENT_TRANSFORM_VIEW,
  type ClientMessage,
} from "../../../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../../../core_protocol/render_transport.ts";
import { type Viewport } from "../../../viewport.ts";
import { initializePointerController } from "../../pointer_controller.ts";
import {
  type EventListenerFn,
  FakeDomElement,
  createFakeListenerTarget,
  installFakeGlobals,
} from "../../testing/fake_dom.ts";

export interface StageBoundsOptions {
  readonly left?: number;
  readonly top?: number;
  readonly width?: number;
  readonly height?: number;
}

export interface ControllerHarness {
  readonly listeners: Map<string, EventListenerFn>;
  readonly globalListeners: Map<string, EventListenerFn>;
  readonly capturedPointers: number[];
  readonly marqueeElement: FakeDomElement;
  readonly sent: ClientMessage[];
  readonly emit: (type: string, event: unknown) => void;
  readonly emitGlobal: (type: string, event: unknown) => void;
  readonly flushRaf: () => void;
  readonly flushPinch: () => void;
  readonly dispose: () => void;
}

export interface SimulatedSpace {
  originX: number;
  originY: number;
  scaleInv: number;
  rotation: number;
  cosRotation: number;
  sinRotation: number;
  stepCos: number;
  stepSin: number;
}

export function makeWheelEvent(overrides: {
  readonly deltaY: number;
  readonly clientX: number;
  readonly clientY: number;
  readonly pinch?: boolean;
  readonly deltaMode?: number;
}): Partial<WheelEvent> {
  return {
    preventDefault: () => {},
    deltaY: overrides.deltaY,
    deltaMode: overrides.deltaMode ?? 0,
    ctrlKey: overrides.pinch ?? false,
    clientX: overrides.clientX,
    clientY: overrides.clientY,
  };
}

export function withControllerHarness(
  scale: number,
  bounds: StageBoundsOptions,
  run: (harness: ControllerHarness) => void,
): void {
  const stageHeight = bounds.height ?? 600;
  const stage = createFakeStage(bounds);
  const sent: ClientMessage[] = [];
  const transport: RenderTransport = {
    sendClientMessage: payload => {
      sent.push(payload);
    },
    sendOverlayResize: () => {},
    sendIndicatorSettings: () => {},
  };
  const globals = installGlobalMocks(stageHeight);
  const dispose = initializePointerController(transport, stage.element, {
    getScale: () => scale,
  } as unknown as Viewport);
  const marqueeElement = stage.children[0];
  assert.ok(marqueeElement);

  try {
    run({
      listeners: stage.listeners,
      globalListeners: globals.listeners,
      capturedPointers: stage.capturedPointers,
      marqueeElement,
      sent,
      emit: (type, event) => {
        const listener = stage.listeners.get(type);
        assert.ok(listener, `Expected listener registered for '${type}'`);
        listener(event);
      },
      emitGlobal: (type, event) => {
        const listener = globals.listeners.get(type);
        assert.ok(listener, `Expected global listener registered for '${type}'`);
        listener(event);
      },
      flushRaf: globals.flushRaf,
      flushPinch: globals.flushPinch,
      dispose,
    });
  } finally {
    dispose();
    globals.restore();
  }
}

export function createSimulatedSpace(
  originX: number,
  originY: number,
  scaleInv: number,
  rotation: number,
): SimulatedSpace {
  const cosRotation = rotation === 0 ? 1 : Math.cos(rotation);
  const sinRotation = rotation === 0 ? 0 : Math.sin(rotation);
  return {
    originX,
    originY,
    scaleInv,
    rotation,
    cosRotation,
    sinRotation,
    stepCos: scaleInv * cosRotation,
    stepSin: scaleInv * sinRotation,
  };
}

export function applyMessageToSpace(space: SimulatedSpace, message: ClientMessage): void {
  if (message.type !== CLIENT_TRANSFORM_VIEW) {
    return;
  }
  if (message.pan !== undefined && (message.pan.dx !== 0 || message.pan.dy !== 0)) {
    const shifted = transformPoint(space, -message.pan.dx, -message.pan.dy);
    space.originX = shifted.x;
    space.originY = shifted.y;
  }
  if (message.anchored !== undefined) {
    applyAnchoredToSpace(space, message.anchored);
  }
}

export function transformPoint(
  space: SimulatedSpace,
  pixelX: number,
  pixelY: number,
): { readonly x: number; readonly y: number } {
  return {
    x: space.originX + pixelY * space.stepSin + pixelX * space.stepCos,
    y: space.originY - pixelY * space.stepCos + pixelX * space.stepSin,
  };
}

export function assertPointClose(
  actual: { readonly x: number; readonly y: number },
  expected: { readonly x: number; readonly y: number },
  tolerance = 1e-11,
): void {
  assert.ok(
    Math.abs(actual.x - expected.x) < tolerance,
    `x mismatch: ${actual.x.toString()} vs ${expected.x.toString()}`,
  );
  assert.ok(
    Math.abs(actual.y - expected.y) < tolerance,
    `y mismatch: ${actual.y.toString()} vs ${expected.y.toString()}`,
  );
}

function applyAnchoredToSpace(space: SimulatedSpace, anchored: AnchoredTransform): void {
  let remaining = Math.max(-10, Math.min(10, anchored.logScale ?? 0));
  for (let step = 0; step < 20 && remaining !== 0; step += 1) {
    const clampedStep = Math.max(-0.5, Math.min(0.5, remaining));
    const nextScale = space.scaleInv * Math.exp(-clampedStep);
    const scaleDelta = space.scaleInv - nextScale;
    const rotatedX = anchored.anchorX * space.cosRotation + anchored.anchorY * space.sinRotation;
    const rotatedY = anchored.anchorX * space.sinRotation - anchored.anchorY * space.cosRotation;
    space.originX += rotatedX * scaleDelta;
    space.originY += rotatedY * scaleDelta;
    space.scaleInv = nextScale;
    space.stepCos = nextScale * space.cosRotation;
    space.stepSin = nextScale * space.sinRotation;
    remaining -= clampedStep;
  }
  const deltaRotation = anchored.deltaRotation ?? 0;
  if (deltaRotation !== 0) {
    const anchorComplex = transformPoint(space, anchored.anchorX, anchored.anchorY);
    const nextRotation = space.rotation + deltaRotation;
    space.rotation = nextRotation;
    space.cosRotation = Math.cos(nextRotation);
    space.sinRotation = Math.sin(nextRotation);
    space.stepCos = space.scaleInv * space.cosRotation;
    space.stepSin = space.scaleInv * space.sinRotation;
    space.originX =
      anchorComplex.x - (anchored.anchorX * space.stepCos + anchored.anchorY * space.stepSin);
    space.originY =
      anchorComplex.y - (anchored.anchorX * space.stepSin - anchored.anchorY * space.stepCos);
  }
}

function createFakeStage(bounds: StageBoundsOptions) {
  const stageLeft = bounds.left ?? 0;
  const stageTop = bounds.top ?? 0;
  const stageWidth = bounds.width ?? 800;
  const stageHeight = bounds.height ?? 600;
  const listenerTarget = createFakeListenerTarget();
  const capturedPointers: number[] = [];
  const children: FakeDomElement[] = [];
  const element = {
    append: (...nodes: FakeDomElement[]): void => {
      children.push(...nodes);
    },
    getBoundingClientRect: () => ({
      left: stageLeft,
      top: stageTop,
      width: stageWidth,
      height: stageHeight,
    }),
    setPointerCapture: (pointerId: number): void => {
      capturedPointers.push(pointerId);
    },
    addEventListener: listenerTarget.addEventListener,
  } as unknown as HTMLElement;
  return { element, listeners: listenerTarget.listeners, capturedPointers, children };
}

function installGlobalMocks(stageHeight: number) {
  const listenerTarget = createFakeListenerTarget();
  const rafCallbacks = new Map<number, () => void>();
  const pinchQueue: (() => void)[] = [];
  let nextRafId = 1;
  const restore = installFakeGlobals([
    ["document", { createElement: (tag: string): FakeDomElement => new FakeDomElement(tag) }],
    ["addEventListener", listenerTarget.addEventListener],
    ["innerHeight", stageHeight],
    ["MessageChannel", createFakeMessageChannelClass(pinchQueue)],
    [
      "requestAnimationFrame",
      (callback: () => void): number => {
        const id = nextRafId;
        nextRafId += 1;
        rafCallbacks.set(id, callback);
        return id;
      },
    ],
    [
      "cancelAnimationFrame",
      (id: number): void => {
        rafCallbacks.delete(id);
      },
    ],
  ]);

  return {
    listeners: listenerTarget.listeners,
    flushRaf: (): void => {
      const pending = [...rafCallbacks.values()];
      rafCallbacks.clear();
      for (const callback of pending) {
        callback();
      }
    },
    flushPinch: (): void => {
      const pending = pinchQueue.splice(0);
      for (const callback of pending) {
        callback();
      }
    },
    restore,
  };
}

function createFakeMessageChannelClass(pinchQueue: (() => void)[]) {
  return class FakeMessageChannel {
    public readonly port1: {
      addEventListener: (
        type: string,
        listener: () => void,
        options?: { readonly signal?: AbortSignal },
      ) => void;
      start: () => void;
      close: () => void;
    };

    public readonly port2: {
      postMessage: () => void;
      close: () => void;
    };

    #listener: (() => void) | undefined = undefined;
    #closed = false;

    constructor() {
      this.port1 = {
        addEventListener: (type, listener, options) => {
          if (type !== "message") {
            return;
          }
          this.#listener = listener;
          options?.signal?.addEventListener("abort", () => {
            this.#listener = undefined;
          });
        },
        start: () => {},
        close: () => {
          this.#closed = true;
          this.#listener = undefined;
        },
      };
      this.port2 = {
        postMessage: () => {
          if (this.#closed) {
            return;
          }
          pinchQueue.push(() => {
            if (!this.#closed) {
              this.#listener?.();
            }
          });
        },
        close: () => {
          this.#closed = true;
        },
      };
    }
  };
}
