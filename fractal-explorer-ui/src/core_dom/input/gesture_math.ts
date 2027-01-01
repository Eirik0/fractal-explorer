import { CLIENT_TRANSFORM_VIEW, type ClientMessage } from "../../core_protocol/protocol_api.ts";

const DOM_DELTA_LINE = 1;
const DOM_DELTA_PAGE = 2;
const LINE_DELTA_PIXELS = 32;
const MOUSE_WHEEL_ZOOM_SENSITIVITY = 0.001;
const PINCH_WHEEL_ZOOM_SENSITIVITY = 0.01;
const MAX_WHEEL_ZOOM_FACTOR = 0.5;
export const MIN_PINCH_DISTANCE_PX: number = 1;
const MIN_MARQUEE_SIZE_PX = 8;
const TAU = Math.PI * 2;

export interface StagePoint {
  readonly x: number;
  readonly y: number;
}

export interface PinchMetrics {
  readonly midX: number;
  readonly midY: number;
  readonly distance: number;
  readonly angle: number;
}

export interface PinchDelta {
  readonly panDx: number;
  readonly panDy: number;
  readonly anchorX: number;
  readonly anchorY: number;
  readonly logScale: number;
  readonly deltaRotation: number;
}

export interface MarqueeRect {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
}

export interface MarqueeGeometry {
  readonly selection: MarqueeRect;
  readonly frame: MarqueeRect;
  readonly canCommit: boolean;
  readonly zoomRatio: number;
}

export function computeWheelZoomFactor(
  deltaY: number,
  deltaMode: number,
  pageHeight: number,
  isPinch = false,
): number {
  const pixels = normalizeWheelPixels(deltaY, deltaMode, pageHeight);
  if (pixels === 0) {
    return 0;
  }
  const sensitivity = isPinch ? PINCH_WHEEL_ZOOM_SENSITIVITY : MOUSE_WHEEL_ZOOM_SENSITIVITY;
  const raw = -pixels * sensitivity;
  return clampNumber(raw, -MAX_WHEEL_ZOOM_FACTOR, MAX_WHEEL_ZOOM_FACTOR);
}

/**
 * Clamps an incoming wheel `deltaLogScale` against the current animation frame's accumulated
 * `usedLogScale` so total wheel zoom per frame stays within `[-0.5, 0.5]` without buffering.
 */
export function clampWheelFrameDelta(usedLogScale: number, deltaLogScale: number): number {
  const clampedTotal = clampNumber(
    usedLogScale + deltaLogScale,
    -MAX_WHEEL_ZOOM_FACTOR,
    MAX_WHEEL_ZOOM_FACTOR,
  );
  return clampedTotal - usedLogScale;
}

export function computePinchMetrics(first: StagePoint, second: StagePoint): PinchMetrics {
  const deltaX = second.x - first.x;
  const deltaY = second.y - first.y;
  return {
    midX: (first.x + second.x) * 0.5,
    midY: (first.y + second.y) * 0.5,
    distance: Math.hypot(deltaX, deltaY),
    angle: Math.atan2(deltaY, deltaX),
  };
}

export function computePinchDelta(
  anchor: PinchMetrics,
  current: PinchMetrics,
): PinchDelta | undefined {
  const panDx = current.midX - anchor.midX;
  const panDy = current.midY - anchor.midY;
  const logScale = computePinchZoomFactor(anchor.distance, current.distance);
  const deltaRotation = computePinchRotationDelta(
    anchor.angle,
    current.angle,
    anchor.distance,
    current.distance,
  );
  if (panDx === 0 && panDy === 0 && logScale === 0 && deltaRotation === 0) {
    return undefined;
  }
  return {
    panDx,
    panDy,
    anchorX: current.midX,
    anchorY: current.midY,
    logScale,
    deltaRotation,
  };
}

export function computePinchZoomFactor(previousDistance: number, currentDistance: number): number {
  if (
    previousDistance < MIN_PINCH_DISTANCE_PX
    || currentDistance < MIN_PINCH_DISTANCE_PX
    || previousDistance === currentDistance
  ) {
    return 0;
  }
  return Math.log(currentDistance / previousDistance);
}

export function computeCenterRotationDelta(
  previous: StagePoint,
  current: StagePoint,
  stageWidth: number,
  stageHeight: number,
): number {
  if (stageWidth <= 0 || stageHeight <= 0) {
    return 0;
  }
  const centerX = stageWidth * 0.5;
  const centerY = stageHeight * 0.5;
  const previousX = previous.x - centerX;
  const previousY = previous.y - centerY;
  const currentX = current.x - centerX;
  const currentY = current.y - centerY;
  return computePinchRotationDelta(
    Math.atan2(previousY, previousX),
    Math.atan2(currentY, currentX),
    Math.hypot(previousX, previousY),
    Math.hypot(currentX, currentY),
  );
}

export function computePinchRotationDelta(
  previousAngle: number,
  currentAngle: number,
  previousDistance: number,
  currentDistance: number,
): number {
  if (
    previousDistance < MIN_PINCH_DISTANCE_PX
    || currentDistance < MIN_PINCH_DISTANCE_PX
    || previousAngle === currentAngle
  ) {
    return 0;
  }
  return wrapAngleDelta(currentAngle - previousAngle);
}

export function computeMarqueeGeometry(
  start: StagePoint,
  current: StagePoint,
  stageWidth: number,
  stageHeight: number,
): MarqueeGeometry | undefined {
  if (stageWidth <= 0 || stageHeight <= 0) {
    return undefined;
  }
  const startX = clampNumber(start.x, 0, stageWidth);
  const startY = clampNumber(start.y, 0, stageHeight);
  const currentX = clampNumber(current.x, 0, stageWidth);
  const currentY = clampNumber(current.y, 0, stageHeight);
  const left = Math.min(startX, currentX);
  const top = Math.min(startY, currentY);
  const width = Math.abs(currentX - startX);
  const height = Math.abs(currentY - startY);
  const selection: MarqueeRect = { left, top, width, height };
  if (width === 0 && height === 0) {
    return { selection, frame: selection, canCommit: false, zoomRatio: 1 };
  }
  const scaleX = width > 0 ? stageWidth / width : Number.POSITIVE_INFINITY;
  const scaleY = height > 0 ? stageHeight / height : Number.POSITIVE_INFINITY;
  const zoomRatio = Math.max(1, Math.min(scaleX, scaleY));
  const frameWidth = stageWidth / zoomRatio;
  const frameHeight = stageHeight / zoomRatio;
  const centerX = left + width * 0.5;
  const centerY = top + height * 0.5;
  const frame: MarqueeRect = {
    left: centerX - frameWidth * 0.5,
    top: centerY - frameHeight * 0.5,
    width: frameWidth,
    height: frameHeight,
  };
  return {
    selection,
    frame,
    canCommit: Math.max(width, height) >= MIN_MARQUEE_SIZE_PX,
    zoomRatio,
  };
}

export function computeMarqueeTransform(
  marquee: MarqueeGeometry,
  stageWidth: number,
  stageHeight: number,
  scale: number,
): ClientMessage | undefined {
  if (!marquee.canCommit || stageWidth <= 0 || stageHeight <= 0 || scale <= 0) {
    return undefined;
  }
  const stageCenterX = stageWidth * 0.5;
  const stageCenterY = stageHeight * 0.5;
  const selectionCenterX = marquee.selection.left + marquee.selection.width * 0.5;
  const selectionCenterY = marquee.selection.top + marquee.selection.height * 0.5;
  const dx = (stageCenterX - selectionCenterX) * scale;
  const dy = (stageCenterY - selectionCenterY) * scale;
  const logScale = Math.log(marquee.zoomRatio);
  const hasPan = dx !== 0 || dy !== 0;
  const hasZoom = logScale !== 0;
  if (!hasPan && !hasZoom) {
    return undefined;
  }
  // CartesianSpace::transform_view applies pan -> zoom -> rotate in order, so translating the
  // selection center to stage center first lets the subsequent zoom anchor cleanly on stage center.
  return {
    type: CLIENT_TRANSFORM_VIEW,
    ...(hasPan ? { pan: { dx, dy } } : {}),
    ...(hasZoom
      ? {
          anchored: {
            anchorX: stageCenterX * scale,
            anchorY: stageCenterY * scale,
            logScale,
          },
        }
      : {}),
  };
}

function wrapAngleDelta(rawDelta: number): number {
  let delta = rawDelta;
  if (delta > Math.PI || delta <= -Math.PI) {
    delta = ((((delta + Math.PI) % TAU) + TAU) % TAU) - Math.PI;
    if (delta === -Math.PI) {
      delta = Math.PI;
    }
  }
  return delta === 0 ? 0 : delta;
}

function normalizeWheelPixels(deltaY: number, deltaMode: number, pageHeight: number): number {
  switch (deltaMode) {
    case DOM_DELTA_LINE: {
      return deltaY * LINE_DELTA_PIXELS;
    }
    case DOM_DELTA_PAGE: {
      return deltaY * pageHeight;
    }
    default: {
      return deltaY;
    }
  }
}

function clampNumber(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}
