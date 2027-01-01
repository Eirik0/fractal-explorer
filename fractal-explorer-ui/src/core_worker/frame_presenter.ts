import { assert } from "../core_protocol/assert.ts";
import { PASS_SPECS } from "../core_protocol/pass_labels.ts";
import { hasReachedSeq } from "../core_protocol/render_transport.ts";
import { type IndicatorSettings, type ViewportPose } from "../core_protocol/transport_api.ts";
import { type ContentTransitionKind } from "./compositor/command_gate.ts";
import { type ReprojectionPlan, computeReprojectionPlan } from "./compositor/reprojection_math.ts";
import { type StridedTileSource, TileSurfaceUploader } from "./compositor/tile_uploader.ts";
import { type SurfaceSize, arePosesEqual, resizeViewportPose } from "./compositor/viewport_pose.ts";
import { type DecodedFrame } from "./frame_decoder.ts";
import { OverlayRenderer } from "./overlay/renderer.ts";

const SCALE_EPSILON = 1e-6;

export interface FramePresenterOptions {
  readonly fractalCanvas: OffscreenCanvas;
  readonly overlayCanvas: OffscreenCanvas;
  readonly pixelRatio: number;
  readonly onFramePainted: (frameSeq: number) => void;
  readonly createOffscreenCanvas?: (width: number, height: number) => OffscreenCanvas;
}

export interface StridedFrameUpdate extends StridedTileSource {
  readonly frameSeq: number;
  readonly renderId: number;
  readonly acknowledgedSeq: number;
  readonly passIndex: number;
  readonly completedPasses: number;
  readonly enabledPasses: number;
  readonly viewportPose: ViewportPose;
  readonly surfaceEpoch: number;
  readonly panX: number;
  readonly panY: number;
  readonly workers: Uint32Array;
  readonly splits: Uint32Array;
  readonly completed: Uint32Array;
}

interface PendingOverlay {
  readonly renderId: number;
  readonly workers: Uint32Array;
  readonly splits: Uint32Array;
  readonly completed: Uint32Array;
}

interface FrameCommitMeta {
  readonly frameSeq: number;
  readonly renderId: number;
  readonly acknowledgedSeq: number;
  readonly passIndex: number;
  readonly completedPasses: number;
  readonly enabledPasses: number;
  readonly viewportPose: ViewportPose;
  readonly surfaceEpoch: number;
  readonly panX: number;
  readonly panY: number;
  readonly width: number;
  readonly height: number;
  readonly workers: Uint32Array;
  readonly splits: Uint32Array;
  readonly completed: Uint32Array;
}

interface SurfaceSlot {
  readonly canvas: OffscreenCanvas;
  readonly context: OffscreenCanvasRenderingContext2D;
  width: number;
  height: number;
  surfaceEpoch: number;
  panX: number;
  panY: number;
  acknowledgedSeq: number;
  passIndex: number;
  pose: ViewportPose;
  completedPasses: number;
  enabledPasses: number;
  completedStep: number | undefined;
  hasWrittenPixels: boolean;
}

interface ContentTransitionGate {
  readonly minSeq: number;
  readonly kind: ContentTransitionKind;
}

/**
 * Thin 2-surface `0 ms` live dark-matte display compositor pairing directly with backend lossless
 * integer pan-shifting (`(surfaceEpoch, panX, panY)`) and coherent `HoldUntilComplete` `pass 0`:
 * - `#base` mirrors backend `SafeImage` in lockstep across integer pans without eroding settled AA
 *   regions, and renders immediately at `120–240 Hz` display pose over the clean dark canvas
 *   backdrop (`imageSmoothingEnabled = false`),
 * - lazy `#incoming` allocates only during new-`surfaceEpoch` zoom/rotate/resize/transition renders
 *   (`alpha = 0` unwritten pixels), preserves same-epoch pan shifts cleanly, and releases
 *   immediately on promotion.
 */
export class FramePresenter {
  readonly #fractalCanvas: OffscreenCanvas;
  readonly #fractalContext: OffscreenCanvasRenderingContext2D;
  readonly #overlayRenderer: OverlayRenderer;
  readonly #uploader: TileSurfaceUploader;
  readonly #createOffscreenCanvas: (width: number, height: number) => OffscreenCanvas;
  readonly #onFramePainted: (frameSeq: number) => void;

  #base: SurfaceSlot | undefined = undefined;
  #incoming: SurfaceSlot | undefined = undefined;
  #displayWidth = 0;
  #displayHeight = 0;
  #targetPose: ViewportPose | undefined = undefined;
  #contentTransition: ContentTransitionGate | undefined = undefined;
  #pendingOverlay: PendingOverlay | undefined = undefined;
  #pendingAckSeq: number | undefined = undefined;
  #needsComposite = false;

  constructor(options: FramePresenterOptions) {
    const fractalContext = options.fractalCanvas.getContext("2d");
    assert(fractalContext, "OffscreenCanvas 2D context unavailable for fractal canvas");
    this.#fractalCanvas = options.fractalCanvas;
    this.#fractalContext = fractalContext;
    this.#overlayRenderer = new OverlayRenderer(options.overlayCanvas, options.pixelRatio);
    this.#createOffscreenCanvas =
      options.createOffscreenCanvas
      ?? ((width: number, height: number): OffscreenCanvas => new OffscreenCanvas(width, height));
    this.#uploader = new TileSurfaceUploader(this.#createOffscreenCanvas);
    this.#onFramePainted = options.onFramePainted;
  }

  public markContentTransition(minSeq: number, kind: ContentTransitionKind): void {
    this.#contentTransition = { minSeq, kind };
  }

  public setTargetPose(pose: ViewportPose | undefined): boolean {
    if (pose === undefined) {
      return false;
    }
    if (this.#targetPose !== undefined && arePosesEqual(this.#targetPose, pose)) {
      return false;
    }
    this.#targetPose = pose;
    if (this.#base?.hasWrittenPixels === true || this.#incoming?.hasWrittenPixels === true) {
      this.#needsComposite = true;
      return true;
    }
    return false;
  }

  public resizeFractal(width: number, height: number): boolean {
    if (width <= 0 || height <= 0) {
      return false;
    }
    if (this.#displayWidth === width && this.#displayHeight === height) {
      return false;
    }
    this.#displayWidth = width;
    this.#displayHeight = height;
    this.#pendingOverlay = undefined;
    if (this.#base?.hasWrittenPixels === true) {
      this.#needsComposite = true;
    }
    return true;
  }

  public resizeOverlay(width: number, height: number, pixelRatio: number): boolean {
    if (width <= 0 || height <= 0) {
      return false;
    }
    return this.#overlayRenderer.resize(width, height, pixelRatio);
  }

  public setIndicators(indicators: IndicatorSettings): void {
    this.#overlayRenderer.setIndicators(indicators);
  }

  public acknowledgeSkippedFrame(frameSeq: number): void {
    this.#pendingAckSeq = frameSeq;
  }

  public applyFrame(frame: DecodedFrame): boolean {
    return this.#ingestFrame(frame, frame.tiles.length > 0, context => {
      this.#uploader.blitDecodedTiles(context, frame.width, frame.height, frame.tiles);
    });
  }

  public applyStridedFrame(frame: StridedFrameUpdate): boolean {
    return this.#ingestFrame(frame, frame.tileCount > 0, context => {
      this.#uploader.blitStridedTiles(context, frame);
    });
  }

  public paint(now: number): boolean {
    if (this.#needsComposite) {
      this.#compositeToDisplay();
      this.#needsComposite = false;
    }

    if (this.#pendingOverlay !== undefined) {
      const pending = this.#pendingOverlay;
      this.#pendingOverlay = undefined;
      this.#overlayRenderer.updateTelemetry(pending, now);
    }

    const fractalWidth = this.#fractalCanvas.width;
    const fractalHeight = this.#fractalCanvas.height;
    const overlayNeedsAnimation =
      fractalWidth > 0 && fractalHeight > 0
        ? this.#overlayRenderer.render(now, fractalWidth, fractalHeight)
        : false;

    if (this.#pendingAckSeq !== undefined) {
      const frameSeq = this.#pendingAckSeq;
      this.#pendingAckSeq = undefined;
      this.#onFramePainted(frameSeq);
    }

    return overlayNeedsAnimation || this.#needsComposite;
  }

  public resetSession(): void {
    if (this.#base !== undefined) {
      this.#base.surfaceEpoch = 0;
    }
    this.#releaseSlot(this.#incoming);
    this.#incoming = undefined;
    this.#contentTransition = undefined;
    this.resetForDisconnect();
  }

  public resetForDisconnect(): void {
    this.#targetPose = undefined;
    this.#pendingAckSeq = undefined;
    this.#pendingOverlay = undefined;
    this.#overlayRenderer.clear();
  }

  #ingestFrame(
    meta: FrameCommitMeta,
    hasTiles: boolean,
    blit: (context: OffscreenCanvasRenderingContext2D) => void,
  ): boolean {
    this.#pendingAckSeq = meta.frameSeq;
    if (!this.#acceptFrameSize(meta.width, meta.height)) {
      return false;
    }

    const base = this.#base;
    if (base === undefined || isMatchingSurface(base, meta)) {
      this.#applyToBaseSurface(meta, hasTiles, blit);
    } else {
      this.#applyToIncomingSurface(meta, hasTiles, blit, base);
    }

    this.#pendingOverlay = {
      renderId: meta.renderId,
      workers: meta.workers,
      splits: meta.splits,
      completed: meta.completed,
    };
    this.#needsComposite = true;
    return true;
  }

  #acceptFrameSize(width: number, height: number): boolean {
    if (this.#displayWidth === 0 || this.#displayHeight === 0) {
      this.#displayWidth = width;
      this.#displayHeight = height;
      return true;
    }
    return width === this.#displayWidth && height === this.#displayHeight;
  }

  #applyToBaseSurface(
    meta: FrameCommitMeta,
    hasTiles: boolean,
    blit: (context: OffscreenCanvasRenderingContext2D) => void,
  ): void {
    let base = this.#base;
    if (base === undefined) {
      base = this.#allocateSlot(meta);
      this.#base = base;
    } else {
      shiftSlotByPanDelta(base, meta.panX, meta.panY);
    }

    if (hasTiles) {
      blit(base.context);
    }
    updateSlotMeta(base, meta, hasTiles);
    this.#releaseSlot(this.#incoming);
    this.#incoming = undefined;
    if (
      meta.completedPasses !== 0
      && (this.#contentTransition === undefined
        || hasReachedSeq(meta.acknowledgedSeq, this.#contentTransition.minSeq))
    ) {
      this.#contentTransition = undefined;
    }
  }

  #applyToIncomingSurface(
    meta: FrameCommitMeta,
    hasTiles: boolean,
    blit: (context: OffscreenCanvasRenderingContext2D) => void,
    base: SurfaceSlot,
  ): void {
    let incoming = this.#incoming;
    const sameIncomingSurface = isMatchingSurface(incoming, meta);

    if (
      incoming === undefined
      || incoming.width !== meta.width
      || incoming.height !== meta.height
    ) {
      this.#releaseSlot(incoming);
      incoming = this.#allocateSlot(meta);
      this.#incoming = incoming;
    } else if (sameIncomingSurface) {
      shiftSlotByPanDelta(incoming, meta.panX, meta.panY);
    } else {
      incoming.context.setTransform(1, 0, 0, 1, 0, 0);
      incoming.context.clearRect(0, 0, meta.width, meta.height);
      incoming.hasWrittenPixels = false;
    }

    if (hasTiles) {
      blit(incoming.context);
    }
    updateSlotMeta(incoming, meta, hasTiles);

    if (this.#shouldPromoteIncoming(incoming, base)) {
      this.#releaseSlot(base);
      this.#base = incoming;
      this.#incoming = undefined;
      this.#contentTransition = undefined;
    }
  }

  #shouldPromoteIncoming(incoming: SurfaceSlot, base: SurfaceSlot): boolean {
    if (incoming.completedPasses === 0) {
      return false;
    }
    if (this.#contentTransition !== undefined) {
      return hasReachedSeq(incoming.acknowledgedSeq, this.#contentTransition.minSeq);
    }
    if (
      base.width !== incoming.width
      || base.height !== incoming.height
      || incoming.completedPasses === incoming.enabledPasses
    ) {
      return true;
    }
    const incomingStep = incoming.completedStep ?? 1;
    if (incomingStep <= 1) {
      return true;
    }
    return incomingStep <= effectiveBaseStepInIncomingPixels(incoming, base) + SCALE_EPSILON;
  }

  #compositeToDisplay(): void {
    const base = this.#base;
    const incoming = this.#incoming;
    const canvasSize = this.#resolveDisplayCanvasSize(base, incoming);
    if (canvasSize === undefined) {
      return;
    }
    this.#syncDisplayCanvasSize(canvasSize);
    const context = this.#fractalContext;
    context.imageSmoothingEnabled = false;

    if (base === undefined || !base.hasWrittenPixels) {
      clearCanvas(context, canvasSize);
      if (incoming?.hasWrittenPixels === true) {
        this.#drawSingleSurface(context, incoming, incoming.pose, canvasSize);
      }
      return;
    }

    const displayPose = this.#resolveDisplayPose(base.pose, canvasSize);
    const baseSize: SurfaceSize = { width: base.width, height: base.height };
    const basePlan = computeReprojectionPlan(base.pose, baseSize, displayPose, canvasSize);
    if (incoming !== undefined && this.#canDrawIncoming(incoming)) {
      this.#compositeTwoSurfaces({ context, base, basePlan, incoming, displayPose, canvasSize });
      return;
    }
    if (!coversViewportOpaquely(base, basePlan)) {
      clearCanvas(context, canvasSize);
    }
    drawPlannedSurface(context, base, basePlan);
  }

  #syncDisplayCanvasSize(canvasSize: SurfaceSize): void {
    if (
      this.#fractalCanvas.width !== canvasSize.width
      || this.#fractalCanvas.height !== canvasSize.height
    ) {
      this.#fractalCanvas.width = canvasSize.width;
      this.#fractalCanvas.height = canvasSize.height;
    }
  }

  #resolveDisplayPose(fallbackPose: ViewportPose, canvasSize: SurfaceSize): ViewportPose {
    if (this.#contentTransition?.kind === "geometry") {
      return fallbackPose;
    }
    const targetPose = this.#targetPose;
    if (targetPose === undefined) {
      return fallbackPose;
    }
    if (
      this.#displayWidth > 0
      && this.#displayHeight > 0
      && (canvasSize.width !== this.#displayWidth || canvasSize.height !== this.#displayHeight)
    ) {
      return resizeViewportPose(
        targetPose,
        { width: this.#displayWidth, height: this.#displayHeight },
        canvasSize,
      );
    }
    return targetPose;
  }

  #canDrawIncoming(incoming: SurfaceSlot): boolean {
    if (!incoming.hasWrittenPixels) {
      return false;
    }
    if (this.#contentTransition === undefined) {
      return true;
    }
    if (!hasReachedSeq(incoming.acknowledgedSeq, this.#contentTransition.minSeq)) {
      return false;
    }
    return this.#contentTransition.kind !== "geometry" || incoming.completedPasses !== 0;
  }

  #compositeTwoSurfaces(options: {
    readonly context: OffscreenCanvasRenderingContext2D;
    readonly base: SurfaceSlot;
    readonly basePlan: ReprojectionPlan;
    readonly incoming: SurfaceSlot;
    readonly displayPose: ViewportPose;
    readonly canvasSize: SurfaceSize;
  }): void {
    const { context, base, basePlan, incoming, displayPose, canvasSize } = options;
    const incomingSize: SurfaceSize = { width: incoming.width, height: incoming.height };
    const incomingPlan = computeReprojectionPlan(
      incoming.pose,
      incomingSize,
      displayPose,
      canvasSize,
    );
    const baseCoversOpaquely = coversViewportOpaquely(base, basePlan);
    const incomingCoversOpaquely = coversViewportOpaquely(incoming, incomingPlan);
    const incomingCoarserThanBase =
      this.#contentTransition === undefined
      && base.width === canvasSize.width
      && base.height === canvasSize.height
      && isIncomingCoarserThanBase(incoming, base);

    if (incomingCoarserThanBase) {
      if (baseCoversOpaquely) {
        drawPlannedSurface(context, base, basePlan);
        return;
      }
      if (!incomingCoversOpaquely) {
        clearCanvas(context, canvasSize);
      }
      drawPlannedSurface(context, incoming, incomingPlan);
      drawPlannedSurface(context, base, basePlan);
      return;
    }

    if (!baseCoversOpaquely && !incomingCoversOpaquely) {
      clearCanvas(context, canvasSize);
    }
    drawPlannedSurface(context, base, basePlan);
    drawPlannedSurface(context, incoming, incomingPlan);
  }

  #drawSingleSurface(
    context: OffscreenCanvasRenderingContext2D,
    slot: SurfaceSlot,
    displayPose: ViewportPose,
    canvasSize: SurfaceSize,
  ): void {
    const slotSize: SurfaceSize = { width: slot.width, height: slot.height };
    const plan = computeReprojectionPlan(slot.pose, slotSize, displayPose, canvasSize);
    drawPlannedSurface(context, slot, plan);
  }

  #resolveDisplayCanvasSize(
    base: SurfaceSlot | undefined,
    incoming: SurfaceSlot | undefined,
  ): SurfaceSize | undefined {
    const targetWidth = this.#displayWidth;
    const targetHeight = this.#displayHeight;
    if (
      targetWidth > 0
      && targetHeight > 0
      && (slotMatchesDimensions(base, targetWidth, targetHeight)
        || slotMatchesDimensions(incoming, targetWidth, targetHeight))
    ) {
      return { width: targetWidth, height: targetHeight };
    }
    const fallback = base ?? incoming;
    return fallback === undefined ? undefined : { width: fallback.width, height: fallback.height };
  }

  #allocateSlot(meta: FrameCommitMeta): SurfaceSlot {
    const canvas = this.#createOffscreenCanvas(meta.width, meta.height);
    const context = canvas.getContext("2d");
    assert(context, "OffscreenCanvas 2D context unavailable for compositor surface");
    context.imageSmoothingEnabled = false;
    return {
      canvas,
      context,
      width: meta.width,
      height: meta.height,
      surfaceEpoch: meta.surfaceEpoch,
      panX: meta.panX,
      panY: meta.panY,
      acknowledgedSeq: meta.acknowledgedSeq,
      passIndex: meta.passIndex,
      pose: meta.viewportPose,
      completedPasses: meta.completedPasses,
      enabledPasses: meta.enabledPasses,
      completedStep: finestCompletedStep(meta.completedPasses),
      hasWrittenPixels: false,
    };
  }

  #releaseSlot(slot: SurfaceSlot | undefined): void {
    if (slot === undefined) {
      return;
    }
    slot.canvas.width = 0;
    slot.canvas.height = 0;
  }
}

function slotMatchesDimensions(
  slot: SurfaceSlot | undefined,
  width: number,
  height: number,
): boolean {
  return slot?.width === width && slot.height === height;
}

function isMatchingSurface(slot: SurfaceSlot | undefined, meta: FrameCommitMeta): boolean {
  return (
    slot !== undefined
    && slot.surfaceEpoch === meta.surfaceEpoch
    && slot.width === meta.width
    && slot.height === meta.height
  );
}

function shiftSlotByPanDelta(slot: SurfaceSlot, nextPanX: number, nextPanY: number): void {
  const dx = (nextPanX - slot.panX) | 0;
  const dy = (nextPanY - slot.panY) | 0;
  if (dx === 0 && dy === 0) {
    return;
  }
  const { width, height } = slot;
  const context = slot.context;
  context.setTransform(1, 0, 0, 1, 0, 0);
  context.imageSmoothingEnabled = false;
  if (Math.abs(dx) >= width || Math.abs(dy) >= height) {
    context.clearRect(0, 0, width, height);
    return;
  }
  // Use "copy" compositing so transparent (alpha = 0) partial strips overwrite stale opaque pixels
  // and newly exposed margins clear atomically per the WHATWG Canvas 2D specification.
  context.globalCompositeOperation = "copy";
  try {
    context.drawImage(slot.canvas, 0, 0, width, height, dx, dy, width, height);
  } finally {
    context.globalCompositeOperation = "source-over";
  }
}

function clearCanvas(context: OffscreenCanvasRenderingContext2D, size: SurfaceSize): void {
  context.setTransform(1, 0, 0, 1, 0, 0);
  context.clearRect(0, 0, size.width, size.height);
}

function drawPlannedSurface(
  context: OffscreenCanvasRenderingContext2D,
  slot: SurfaceSlot,
  plan: ReprojectionPlan,
): void {
  if (!plan.intersectsViewport) {
    return;
  }
  const { a, b, c, d, e, f } = plan.matrix;
  context.setTransform(a, b, c, d, e, f);
  context.drawImage(slot.canvas, 0, 0, slot.width, slot.height, 0, 0, slot.width, slot.height);
}

function updateSlotMeta(slot: SurfaceSlot, meta: FrameCommitMeta, hasTiles: boolean): void {
  slot.surfaceEpoch = meta.surfaceEpoch;
  slot.panX = meta.panX;
  slot.panY = meta.panY;
  slot.acknowledgedSeq = meta.acknowledgedSeq;
  slot.passIndex = meta.passIndex;
  slot.pose = meta.viewportPose;
  slot.completedPasses = meta.completedPasses;
  slot.enabledPasses = meta.enabledPasses;
  slot.completedStep = finestCompletedStep(meta.completedPasses);
  if (hasTiles || meta.completedPasses !== 0) {
    slot.hasWrittenPixels = true;
  }
}

function finestCompletedStep(completedPasses: number): number | undefined {
  if (completedPasses === 0) {
    return undefined;
  }
  const highestBit = 31 - Math.clz32(completedPasses >>> 0);
  const spec = PASS_SPECS[Math.min(highestBit, PASS_SPECS.length - 1)];
  return spec?.step ?? 1;
}

function coversViewportOpaquely(slot: SurfaceSlot, plan: ReprojectionPlan): boolean {
  return slot.completedPasses !== 0 && plan.coversViewport;
}

function isIncomingCoarserThanBase(incoming: SurfaceSlot, base: SurfaceSlot): boolean {
  const activeStep =
    incoming.completedStep
    ?? PASS_SPECS[Math.min(incoming.passIndex, PASS_SPECS.length - 1)]?.step
    ?? 64;
  return activeStep > effectiveBaseStepInIncomingPixels(incoming, base) + SCALE_EPSILON;
}

function effectiveBaseStepInIncomingPixels(incoming: SurfaceSlot, base: SurfaceSlot): number {
  return (base.completedStep ?? 1) * (base.pose.scaleInv / incoming.pose.scaleInv);
}
