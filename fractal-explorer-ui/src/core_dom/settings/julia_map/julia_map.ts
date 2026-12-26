import { type JuliaMapDom, createJuliaMapDom } from "./julia_map_dom.ts";
import {
  type ComplexPoint,
  mandelbrotPointToNormalized,
  nudgeCoordinate,
  pixelToMandelbrotPoint,
  resolveMapArrowDelta,
} from "./julia_map_math.ts";

export class InlineJuliaMap {
  public readonly element: HTMLDivElement;

  readonly #dom: JuliaMapDom;
  readonly #onSelect: (cx: number, cy: number) => void;

  #currentCx: number;
  #currentCy: number;
  #activePointerId: number | undefined = undefined;
  #pendingPick: ComplexPoint | undefined = undefined;
  #rafId: number | undefined = undefined;

  constructor(
    initialCx: number,
    initialCy: number,
    onSelect: (cx: number, cy: number) => void,
    signal: AbortSignal,
  ) {
    this.#onSelect = onSelect;
    this.#currentCx = initialCx;
    this.#currentCy = initialCy;
    this.#dom = createJuliaMapDom(mandelbrotPointToNormalized(initialCx, initialCy));
    this.element = this.#dom.element;

    const { mapFrame } = this.#dom;
    mapFrame.addEventListener(
      "pointerdown",
      (event: PointerEvent) => {
        this.#handlePointerDown(event);
      },
      { signal },
    );
    mapFrame.addEventListener(
      "pointermove",
      (event: PointerEvent) => {
        this.#handlePointerMove(event);
      },
      { signal },
    );
    mapFrame.addEventListener(
      "pointerup",
      (event: PointerEvent) => {
        this.#handlePointerUp(event);
      },
      { signal },
    );

    const onCancel = (event: PointerEvent): void => {
      this.#handlePointerCancel(event);
    };

    mapFrame.addEventListener("pointercancel", onCancel, { signal });
    mapFrame.addEventListener("lostpointercapture", onCancel, { signal });
    mapFrame.addEventListener(
      "keydown",
      (event: KeyboardEvent) => {
        this.#handleKeyDown(event);
      },
      { signal },
    );
    signal.addEventListener(
      "abort",
      () => {
        this.cancelPending();
      },
      { once: true },
    );
  }

  public sync(cx: number, cy: number): void {
    this.#currentCx = cx;
    this.#currentCy = cy;
    if (this.#pendingPick === undefined) {
      this.#dom.setReticle(mandelbrotPointToNormalized(cx, cy));
    }
  }

  public cancelPending(): void {
    this.#releaseActivePointer();
    this.#pendingPick = undefined;
    this.#cancelPendingFrame();
  }

  #handlePointerDown(event: PointerEvent): void {
    if (
      this.#activePointerId !== undefined
      || (event.pointerType !== "touch" && event.button !== 0)
    ) {
      return;
    }
    event.preventDefault();
    this.#dom.mapFrame.focus({ preventScroll: true });
    this.#activePointerId = event.pointerId;
    this.#dom.mapFrame.setPointerCapture(event.pointerId);
    this.#queuePointerPick(event);
  }

  #handlePointerMove(event: PointerEvent): void {
    if (this.#activePointerId !== event.pointerId) {
      return;
    }
    event.preventDefault();
    this.#queuePointerPick(event);
  }

  #handlePointerUp(event: PointerEvent): void {
    if (this.#activePointerId !== event.pointerId) {
      return;
    }
    this.#releaseActivePointer();
    this.#cancelPendingFrame();
    this.#flushPendingPick();
  }

  #handlePointerCancel(event: PointerEvent): void {
    if (this.#activePointerId !== event.pointerId) {
      return;
    }
    this.#abortActiveDrag();
  }

  #handleKeyDown(event: KeyboardEvent): void {
    if (event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }
    if (event.key === "Escape" && this.#activePointerId !== undefined) {
      event.preventDefault();
      this.#abortActiveDrag();
      return;
    }
    const delta = resolveMapArrowDelta(event.key, event.shiftKey);
    if (!delta) {
      return;
    }
    event.preventDefault();
    this.#pendingPick = undefined;
    this.#cancelPendingFrame();
    const nextCx = delta.dx !== 0 ? nudgeCoordinate(this.#currentCx, delta.dx) : this.#currentCx;
    const nextCy = delta.dy !== 0 ? nudgeCoordinate(this.#currentCy, delta.dy) : this.#currentCy;
    this.#currentCx = nextCx;
    this.#currentCy = nextCy;
    this.#dom.setReticle(mandelbrotPointToNormalized(nextCx, nextCy));
    this.#onSelect(nextCx, nextCy);
  }

  #queuePointerPick(event: PointerEvent): void {
    const rect = this.#dom.mapFrame.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) {
      this.#abortActiveDrag();
      return;
    }
    const point = pixelToMandelbrotPoint(
      event.clientX - rect.left,
      event.clientY - rect.top,
      rect.width,
      rect.height,
    );
    this.#pendingPick = point;
    this.#dom.setReticle(mandelbrotPointToNormalized(point.cx, point.cy));
    this.#schedulePendingFlush();
  }

  #abortActiveDrag(): void {
    this.#releaseActivePointer();
    this.#pendingPick = undefined;
    this.#cancelPendingFrame();
    this.#dom.setReticle(mandelbrotPointToNormalized(this.#currentCx, this.#currentCy));
  }

  #releaseActivePointer(): void {
    const pointerId = this.#activePointerId;
    if (pointerId === undefined) {
      return;
    }
    this.#activePointerId = undefined;
    if (this.#dom.mapFrame.hasPointerCapture(pointerId)) {
      this.#dom.mapFrame.releasePointerCapture(pointerId);
    }
  }

  #schedulePendingFlush(): void {
    if (this.#rafId !== undefined) {
      return;
    }
    this.#rafId = globalThis.requestAnimationFrame(() => {
      this.#rafId = undefined;
      this.#flushPendingPick();
    });
  }

  #flushPendingPick(): void {
    const pick = this.#pendingPick;
    if (pick === undefined) {
      return;
    }
    this.#pendingPick = undefined;
    this.#currentCx = pick.cx;
    this.#currentCy = pick.cy;
    this.#onSelect(pick.cx, pick.cy);
  }

  #cancelPendingFrame(): void {
    if (this.#rafId !== undefined) {
      globalThis.cancelAnimationFrame(this.#rafId);
      this.#rafId = undefined;
    }
  }
}
