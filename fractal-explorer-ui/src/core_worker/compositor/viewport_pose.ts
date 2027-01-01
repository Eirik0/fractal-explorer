import { assert } from "../../core_protocol/assert.ts";
import {
  type AnchoredTransform,
  type ClientTransformView,
  MAX_TRANSFORM_LOG_SCALE,
  MAX_ZOOM_STEP,
  MAX_ZOOM_STEPS,
  MIN_PIXEL_ULP_MULTIPLIER,
  type PanDelta,
  ROTATED_MIN_PIXEL_ULP_MULTIPLIER,
} from "../../core_protocol/protocol_api.ts";
import { type ViewportPose } from "../../core_protocol/transport_api.ts";

const TAU = Math.PI * 2;
const MIN_PIXEL_RELATIVE_STEP = Number.EPSILON * MIN_PIXEL_ULP_MULTIPLIER;
const ROTATED_MIN_PIXEL_RELATIVE_STEP = Number.EPSILON * ROTATED_MIN_PIXEL_ULP_MULTIPLIER;
const F64_MIN_POSITIVE = 2.225_073_858_507_201_4e-308;

export interface SurfaceSize {
  readonly width: number;
  readonly height: number;
}

export interface ViewportViewPayload {
  readonly centerX: number;
  readonly centerY: number;
  readonly span: number;
  readonly rotation: number;
}

/**
 * Applies an atomic `ClientTransformView` (`pan -> zoom -> rotate`) to `pose` while enforcing
 * `CartesianSpace`'s exact `f64` per-pixel ULP precision floor so client preview poses never
 * diverge past the Rust backend's zoom ceiling.
 */
export function applyViewTransformToPose(
  pose: ViewportPose,
  size: SurfaceSize,
  transform: ClientTransformView,
): ViewportPose {
  assertValidSize(size);
  let next = pose;
  if (transform.pan !== undefined && (transform.pan.dx !== 0 || transform.pan.dy !== 0)) {
    next = applyPanToPose(next, size, transform.pan);
  }
  if (transform.anchored !== undefined) {
    next = applyAnchoredToPose(next, size, transform.anchored);
  }
  return next;
}

/**
 * Predicts a resized viewport pose preserving complex center, area (`scaleInv * sqrt(w * h)`), and
 * rotation (matching `CartesianSpace::set_image_size`).
 */
export function resizeViewportPose(
  pose: ViewportPose,
  previousSize: SurfaceSize,
  nextSize: SurfaceSize,
): ViewportPose {
  assertValidSize(previousSize);
  assertValidSize(nextSize);
  if (previousSize.width === nextSize.width && previousSize.height === nextSize.height) {
    return pose;
  }
  const previousArea = previousSize.width * previousSize.height;
  const nextArea = nextSize.width * nextSize.height;
  const candidate: ViewportPose = {
    ...pose,
    scaleInv: pose.scaleInv * Math.sqrt(previousArea / nextArea),
  };
  return isValidCartesianPose(candidate, nextSize) ? candidate : pose;
}

/**
 * Converts a `(pose, size)` pair into the resolution- and DPR-invariant `CLIENT_SET_VIEW` payload
 * (`span = scaleInv * sqrt(width * height)`).
 */
export function poseToViewportView(pose: ViewportPose, size: SurfaceSize): ViewportViewPayload {
  assertValidSize(size);
  return {
    centerX: normalizeZero(pose.centerX),
    centerY: normalizeZero(pose.centerY),
    span: pose.scaleInv * Math.sqrt(size.width * size.height),
    rotation: normalizeRotation(pose.rotation),
  };
}

/**
 * Mirrors `CartesianSpace::is_valid` (`f64` per-pixel ULP floor across all 4 viewport corners and
 * finite `span = scaleInv * sqrt(width * height)`).
 */
export function isValidCartesianPose(pose: ViewportPose, size: SurfaceSize): boolean {
  if (
    !Number.isFinite(pose.centerX)
    || !Number.isFinite(pose.centerY)
    || !Number.isFinite(pose.scaleInv)
    || pose.scaleInv < F64_MIN_POSITIVE
    || !Number.isFinite(pose.rotation)
  ) {
    return false;
  }
  if (!Number.isFinite(pose.scaleInv * Math.sqrt(size.width * size.height))) {
    return false;
  }
  return pose.rotation === 0 ? isValidUnrotatedPose(pose, size) : isValidRotatedPose(pose, size);
}

export function arePosesEqual(
  left: ViewportPose | undefined,
  right: ViewportPose | undefined,
): boolean {
  if (left === right) {
    return true;
  }
  if (left === undefined || right === undefined) {
    return false;
  }
  return (
    Object.is(left.centerX, right.centerX)
    && Object.is(left.centerY, right.centerY)
    && Object.is(left.scaleInv, right.scaleInv)
    && Object.is(left.rotation, right.rotation)
  );
}

/**
 * Normalizes a finite angle in radians into `(-PI, PI]`, mapping `-0` and multiples of `2 * PI`
 * to exact `+0` (matching `CartesianSpace::normalize_rotation`).
 */
export function normalizeRotation(radians: number): number {
  assert(Number.isFinite(radians), "Rotation angle must be finite");
  const remainder = radians % TAU;
  const wrapped = remainder < 0 ? remainder + TAU : remainder;
  const signed = wrapped > Math.PI ? wrapped - TAU : wrapped;
  return signed === 0 ? 0 : signed;
}

export function assertValidSize(size: SurfaceSize): void {
  assert(
    Number.isFinite(size.width)
      && size.width > 0
      && Number.isFinite(size.height)
      && size.height > 0,
    "Surface dimensions must be finite and positive",
  );
}

export function normalizeZero(value: number): number {
  return value === 0 ? 0 : value;
}

function applyPanToPose(pose: ViewportPose, size: SurfaceSize, pan: PanDelta): ViewportPose {
  if (!Number.isFinite(pan.dx) || !Number.isFinite(pan.dy)) {
    return pose;
  }
  const cosRotation = pose.rotation === 0 ? 1 : Math.cos(pose.rotation);
  const sinRotation = pose.rotation === 0 ? 0 : Math.sin(pose.rotation);
  const candidate: ViewportPose = {
    centerX: pose.centerX - (pan.dx * cosRotation + pan.dy * sinRotation) * pose.scaleInv,
    centerY: pose.centerY - (pan.dx * sinRotation - pan.dy * cosRotation) * pose.scaleInv,
    scaleInv: pose.scaleInv,
    rotation: pose.rotation,
  };
  return isValidCartesianPose(candidate, size) ? candidate : pose;
}

function applyAnchoredToPose(
  pose: ViewportPose,
  size: SurfaceSize,
  anchored: AnchoredTransform,
): ViewportPose {
  if (!Number.isFinite(anchored.anchorX) || !Number.isFinite(anchored.anchorY)) {
    return pose;
  }
  let next = pose;
  const logScale = anchored.logScale ?? 0;
  if (logScale !== 0 && Number.isFinite(logScale)) {
    next = applyZoomToPose(next, size, anchored.anchorX, anchored.anchorY, logScale);
  }
  const deltaRotation = anchored.deltaRotation ?? 0;
  if (deltaRotation !== 0 && Number.isFinite(deltaRotation)) {
    next = applyRotationToPose(next, size, anchored.anchorX, anchored.anchorY, deltaRotation);
  }
  return next;
}

function applyZoomToPose(
  pose: ViewportPose,
  size: SurfaceSize,
  anchorX: number,
  anchorY: number,
  logScale: number,
): ViewportPose {
  const offsetX = anchorX - size.width * 0.5;
  const offsetY = anchorY - size.height * 0.5;
  const cosRotation = pose.rotation === 0 ? 1 : Math.cos(pose.rotation);
  const sinRotation = pose.rotation === 0 ? 0 : Math.sin(pose.rotation);
  let current = pose;
  let remaining = Math.max(-MAX_TRANSFORM_LOG_SCALE, Math.min(MAX_TRANSFORM_LOG_SCALE, logScale));
  for (let stepIndex = 0; stepIndex < MAX_ZOOM_STEPS && remaining !== 0; stepIndex += 1) {
    const step = Math.max(-MAX_ZOOM_STEP, Math.min(MAX_ZOOM_STEP, remaining));
    const nextScale = current.scaleInv * Math.exp(-step);
    const scaleDelta = current.scaleInv - nextScale;
    const candidate: ViewportPose = {
      centerX: current.centerX + (offsetX * cosRotation + offsetY * sinRotation) * scaleDelta,
      centerY: current.centerY + (offsetX * sinRotation - offsetY * cosRotation) * scaleDelta,
      scaleInv: nextScale,
      rotation: current.rotation,
    };
    if (!isValidCartesianPose(candidate, size)) {
      break;
    }
    current = candidate;
    remaining -= step;
  }
  return current;
}

function applyRotationToPose(
  pose: ViewportPose,
  size: SurfaceSize,
  anchorX: number,
  anchorY: number,
  deltaRotation: number,
): ViewportPose {
  const offsetX = anchorX - size.width * 0.5;
  const offsetY = anchorY - size.height * 0.5;
  const cosBefore = pose.rotation === 0 ? 1 : Math.cos(pose.rotation);
  const sinBefore = pose.rotation === 0 ? 0 : Math.sin(pose.rotation);
  const anchorRe = pose.centerX + (offsetX * cosBefore + offsetY * sinBefore) * pose.scaleInv;
  const anchorIm = pose.centerY + (offsetX * sinBefore - offsetY * cosBefore) * pose.scaleInv;

  const nextRotation = normalizeRotation(pose.rotation + deltaRotation);
  const cosAfter = nextRotation === 0 ? 1 : Math.cos(nextRotation);
  const sinAfter = nextRotation === 0 ? 0 : Math.sin(nextRotation);
  const candidate: ViewportPose = {
    centerX: anchorRe - (offsetX * cosAfter + offsetY * sinAfter) * pose.scaleInv,
    centerY: anchorIm - (offsetX * sinAfter - offsetY * cosAfter) * pose.scaleInv,
    scaleInv: pose.scaleInv,
    rotation: nextRotation,
  };
  return isValidCartesianPose(candidate, size) ? candidate : pose;
}

function isValidUnrotatedPose(pose: ViewportPose, size: SurfaceSize): boolean {
  const halfWidth = 0.5 * size.width;
  const halfHeight = 0.5 * size.height;
  const originX = pose.centerX - halfWidth * pose.scaleInv;
  const originY = pose.centerY + halfHeight * pose.scaleInv;
  const endX = originX + size.width * pose.scaleInv;
  const endY = originY - size.height * pose.scaleInv;
  if (
    !Number.isFinite(originX)
    || !Number.isFinite(originY)
    || !Number.isFinite(endX)
    || !Number.isFinite(endY)
  ) {
    return false;
  }
  const maxCoord = Math.max(Math.abs(originX), Math.abs(originY), Math.abs(endX), Math.abs(endY));
  const minScale = Math.max(maxCoord * MIN_PIXEL_RELATIVE_STEP, F64_MIN_POSITIVE);
  return pose.scaleInv >= minScale;
}

function isValidRotatedPose(pose: ViewportPose, size: SurfaceSize): boolean {
  const halfWidth = 0.5 * size.width;
  const halfHeight = 0.5 * size.height;
  const stepCos = pose.scaleInv * Math.cos(pose.rotation);
  const stepSin = pose.scaleInv * Math.sin(pose.rotation);
  const originX = pose.centerX - (halfWidth * stepCos + halfHeight * stepSin);
  const originY = pose.centerY - (halfWidth * stepSin - halfHeight * stepCos);
  const coords = [
    originX,
    originY,
    originX + size.width * stepCos,
    originY + size.width * stepSin,
    originX + size.height * stepSin,
    originY - size.height * stepCos,
    originX + size.width * stepCos + size.height * stepSin,
    originY + size.width * stepSin - size.height * stepCos,
  ];
  let maxCoord = 0;
  for (const coord of coords) {
    if (!Number.isFinite(coord)) {
      return false;
    }
    maxCoord = Math.max(maxCoord, Math.abs(coord));
  }
  const minDominantStep = Math.max(maxCoord * ROTATED_MIN_PIXEL_RELATIVE_STEP, F64_MIN_POSITIVE);
  return Math.max(Math.abs(stepCos), Math.abs(stepSin)) >= minDominantStep;
}
