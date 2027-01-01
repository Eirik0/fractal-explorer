import { type ViewportPose } from "../../core_protocol/transport_api.ts";
import {
  type SurfaceSize,
  assertValidSize,
  normalizeRotation,
  normalizeZero,
} from "./viewport_pose.ts";

const LINEAR_IDENTITY_TOLERANCE = 1e-9;
const INTEGER_TRANSLATION_TOLERANCE = 1e-6;
const VIEWPORT_COVERAGE_TOLERANCE = 1e-6;
const MIN_SAFE_SCALE_RATIO = 1e-5;
const MAX_SAFE_SCALE_RATIO = 1e5;
const MAX_SAFE_TRANSLATION_PX = 1e7;

export interface AffineMatrix2d {
  readonly a: number;
  readonly b: number;
  readonly c: number;
  readonly d: number;
  readonly e: number;
  readonly f: number;
}

export interface ReprojectionPlan {
  readonly matrix: AffineMatrix2d;
  readonly scaleRatio: number;
  readonly intersectsViewport: boolean;
  readonly coversViewport: boolean;
}

/**
 * Computes the exact Canvas 2D `setTransform(a, b, c, d, e, f)` matrix mapping source pixels
 * `(sourcePose, sourceSize)` onto target pixels `(targetPose, targetSize)`, along with integer
 * snapping, Canvas 2D `f32` numerical safety bounds, and exact 2D oriented-box viewport
 * intersection.
 */
export function computeReprojectionPlan(
  sourcePose: ViewportPose,
  sourceSize: SurfaceSize,
  targetPose: ViewportPose,
  targetSize: SurfaceSize,
): ReprojectionPlan {
  assertValidSize(sourceSize);
  assertValidSize(targetSize);

  const scaleRatio = sourcePose.scaleInv / targetPose.scaleInv;
  const deltaRotation = normalizeRotation(targetPose.rotation - sourcePose.rotation);
  const matrix = buildSnappedMatrix({
    sourcePose,
    sourceSize,
    targetPose,
    targetSize,
    scaleRatio,
    deltaRotation,
  });
  const isNumericallySafe = checkMatrixSafety(matrix, scaleRatio);
  const coverage = isNumericallySafe
    ? analyzeQuadViewportCoverage(matrix, sourceSize, targetSize)
    : { intersectsViewport: false, coversViewport: false };

  return {
    matrix,
    scaleRatio,
    intersectsViewport: coverage.intersectsViewport,
    coversViewport: coverage.coversViewport,
  };
}

function buildSnappedMatrix(options: {
  readonly sourcePose: ViewportPose;
  readonly sourceSize: SurfaceSize;
  readonly targetPose: ViewportPose;
  readonly targetSize: SurfaceSize;
  readonly scaleRatio: number;
  readonly deltaRotation: number;
}): AffineMatrix2d {
  const { sourcePose, sourceSize, targetPose, targetSize, scaleRatio, deltaRotation } = options;
  const deltaCenterX = sourcePose.centerX - targetPose.centerX;
  const deltaCenterY = sourcePose.centerY - targetPose.centerY;
  const cosTarget = targetPose.rotation === 0 ? 1 : Math.cos(targetPose.rotation);
  const sinTarget = targetPose.rotation === 0 ? 0 : Math.sin(targetPose.rotation);
  const offsetX = (deltaCenterX * cosTarget + deltaCenterY * sinTarget) / targetPose.scaleInv;
  const offsetY = (deltaCenterX * sinTarget - deltaCenterY * cosTarget) / targetPose.scaleInv;

  const sourceHalfX = sourceSize.width * 0.5;
  const sourceHalfY = sourceSize.height * 0.5;
  const targetHalfX = targetSize.width * 0.5;
  const targetHalfY = targetSize.height * 0.5;

  if (
    Math.abs(scaleRatio - 1) <= LINEAR_IDENTITY_TOLERANCE
    && Math.abs(deltaRotation) <= LINEAR_IDENTITY_TOLERANCE
  ) {
    return snapPureTranslation(
      targetHalfX + offsetX - sourceHalfX,
      targetHalfY + offsetY - sourceHalfY,
    );
  }

  const linear = computeScreenLinear(scaleRatio, deltaRotation);
  const e = targetHalfX + offsetX - (linear.a * sourceHalfX + linear.c * sourceHalfY);
  const f = targetHalfY + offsetY - (linear.b * sourceHalfX + linear.d * sourceHalfY);
  return {
    a: normalizeZero(linear.a),
    b: normalizeZero(linear.b),
    c: normalizeZero(linear.c),
    d: normalizeZero(linear.d),
    e: normalizeZero(e),
    f: normalizeZero(f),
  };
}

function snapPureTranslation(rawE: number, rawF: number): AffineMatrix2d {
  const snappedE = Math.round(rawE);
  const snappedF = Math.round(rawF);
  const isExactIntegerTranslation =
    Math.abs(rawE - snappedE) <= INTEGER_TRANSLATION_TOLERANCE
    && Math.abs(rawF - snappedF) <= INTEGER_TRANSLATION_TOLERANCE;
  return {
    a: 1,
    b: 0,
    c: 0,
    d: 1,
    e: normalizeZero(isExactIntegerTranslation ? snappedE : rawE),
    f: normalizeZero(isExactIntegerTranslation ? snappedF : rawF),
  };
}

function computeScreenLinear(
  scaleRatio: number,
  deltaRotation: number,
): { readonly a: number; readonly b: number; readonly c: number; readonly d: number } {
  const cosDelta = deltaRotation === 0 ? 1 : Math.cos(deltaRotation);
  const sinDelta = deltaRotation === 0 ? 0 : Math.sin(deltaRotation);
  const a = scaleRatio * cosDelta;
  const b = scaleRatio * sinDelta;
  return { a, b, c: -b, d: a };
}

function checkMatrixSafety(matrix: AffineMatrix2d, scaleRatio: number): boolean {
  if (
    !Number.isFinite(scaleRatio)
    || scaleRatio < MIN_SAFE_SCALE_RATIO
    || scaleRatio > MAX_SAFE_SCALE_RATIO
  ) {
    return false;
  }
  return (
    areMatrixValuesFinite(matrix)
    && Math.abs(matrix.e) <= MAX_SAFE_TRANSLATION_PX
    && Math.abs(matrix.f) <= MAX_SAFE_TRANSLATION_PX
  );
}

function areMatrixValuesFinite(matrix: AffineMatrix2d): boolean {
  return (
    Number.isFinite(matrix.a)
    && Number.isFinite(matrix.b)
    && Number.isFinite(matrix.c)
    && Number.isFinite(matrix.d)
    && Number.isFinite(matrix.e)
    && Number.isFinite(matrix.f)
  );
}

function analyzeQuadViewportCoverage(
  matrix: AffineMatrix2d,
  sourceSize: SurfaceSize,
  targetSize: SurfaceSize,
): { readonly intersectsViewport: boolean; readonly coversViewport: boolean } {
  // Separating Axis Theorem across the 2 target axes and 2 source axes (via inverse similarity);
  // full target viewport coverage holds iff all 4 target corners map inside `[0, width] x [0, height]`.
  const width = sourceSize.width;
  const height = sourceSize.height;
  const x0 = matrix.e;
  const y0 = matrix.f;
  const x1 = matrix.a * width + matrix.e;
  const y1 = matrix.b * width + matrix.f;
  const x2 = matrix.c * height + matrix.e;
  const y2 = matrix.d * height + matrix.f;
  const x3 = matrix.a * width + matrix.c * height + matrix.e;
  const y3 = matrix.b * width + matrix.d * height + matrix.f;

  if (
    Math.max(x0, x1, x2, x3) <= 0
    || Math.min(x0, x1, x2, x3) >= targetSize.width
    || Math.max(y0, y1, y2, y3) <= 0
    || Math.min(y0, y1, y2, y3) >= targetSize.height
  ) {
    return { intersectsViewport: false, coversViewport: false };
  }

  const determinant = matrix.a * matrix.d - matrix.b * matrix.c;
  if (!Number.isFinite(determinant) || determinant <= 0) {
    return { intersectsViewport: false, coversViewport: false };
  }
  const inverseDeterminant = 1 / determinant;
  const invA = matrix.d * inverseDeterminant;
  const invB = -matrix.b * inverseDeterminant;
  const invC = -matrix.c * inverseDeterminant;
  const invD = matrix.a * inverseDeterminant;

  const targetWidth = targetSize.width;
  const targetHeight = targetSize.height;
  const u0 = invA * -matrix.e + invC * -matrix.f;
  const v0 = invB * -matrix.e + invD * -matrix.f;
  const u1 = invA * (targetWidth - matrix.e) + invC * -matrix.f;
  const v1 = invB * (targetWidth - matrix.e) + invD * -matrix.f;
  const u2 = invA * -matrix.e + invC * (targetHeight - matrix.f);
  const v2 = invB * -matrix.e + invD * (targetHeight - matrix.f);
  const u3 = invA * (targetWidth - matrix.e) + invC * (targetHeight - matrix.f);
  const v3 = invB * (targetWidth - matrix.e) + invD * (targetHeight - matrix.f);

  const minU = Math.min(u0, u1, u2, u3);
  const maxU = Math.max(u0, u1, u2, u3);
  const minV = Math.min(v0, v1, v2, v3);
  const maxV = Math.max(v0, v1, v2, v3);
  return evaluateSourceCoverageBounds(minU, maxU, minV, maxV, sourceSize);
}

function evaluateSourceCoverageBounds(
  minU: number,
  maxU: number,
  minV: number,
  maxV: number,
  sourceSize: SurfaceSize,
): { readonly intersectsViewport: boolean; readonly coversViewport: boolean } {
  const { width, height } = sourceSize;
  const intersectsViewport = maxU > 0 && minU < width && maxV > 0 && minV < height;
  const coversViewport =
    intersectsViewport
    && minU >= -VIEWPORT_COVERAGE_TOLERANCE
    && maxU <= width + VIEWPORT_COVERAGE_TOLERANCE
    && minV >= -VIEWPORT_COVERAGE_TOLERANCE
    && maxV <= height + VIEWPORT_COVERAGE_TOLERANCE;
  return { intersectsViewport, coversViewport };
}
