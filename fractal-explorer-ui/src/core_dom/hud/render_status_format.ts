import { assert } from "../../core_protocol/assert.ts";
import { NATIVE_RESOLUTION_PASS_INDEX, PASS_SPECS } from "../../core_protocol/pass_labels.ts";
import { PASS_COUNT } from "../../core_protocol/protocol_api.ts";
import {
  type RenderProgressState,
  type RenderStatusSnapshot,
  type ViewportTelemetry,
} from "../../core_protocol/transport_api.ts";

const FULL_PASS_PROGRESS = 255;
const MIN_COORDINATE_DECIMALS = 3;
const MAX_COORDINATE_DECIMALS = 15;
const SCIENTIFIC_LOWER_BOUND = 0.01;
const SCIENTIFIC_UPPER_BOUND = 1_000;
const DEGREES_PER_RADIAN = 180 / Math.PI;
const SUPERSCRIPT_DIGITS = "⁰¹²³⁴⁵⁶⁷⁸⁹";
const SUPERSCRIPT_MINUS = "⁻";
const ZERO_CHAR_CODE = 48;

export interface PassProgressTier {
  readonly label: string;
  readonly ratio: number;
  readonly percent: number;
}

export interface FormattedRenderProgress {
  readonly active: boolean;
  readonly tiers: readonly PassProgressTier[];
  readonly overallPercent: number;
  readonly centerLabel: string;
  readonly ariaValueText: string;
  readonly settled: boolean;
}

export interface FormattedRenderStatus {
  readonly progress: FormattedRenderProgress;
  readonly viewport?: ViewportTelemetry | undefined;
}

export interface FormattedViewReadout {
  readonly centerLabel: string;
  readonly scaleLabel: string;
  readonly rotationLabel: string;
  readonly resolutionLabel: string;
}

type LiveRenderProgress = Extract<RenderProgressState, { readonly phase: "progress" }>;

export function formatRenderStatus(status: RenderStatusSnapshot): FormattedRenderStatus {
  return {
    progress: formatRenderProgress(status.progress),
    viewport: status.viewport,
  };
}

export function formatRenderProgress(progress: RenderProgressState): FormattedRenderProgress {
  switch (progress.phase) {
    case "empty": {
      const label = progress.active ? "Rendering…" : "Idle";
      const aria = progress.active ? "Rendering" : "Idle";
      return {
        active: progress.active,
        tiers: [],
        overallPercent: 0,
        centerLabel: label,
        ariaValueText: aria,
        settled: false,
      };
    }
    case "restarting": {
      const tiers = buildEmptyPassTiers(progress.enabledPasses);
      assert(tiers.length > 0, "Restarting progress must enable at least one pass");
      return {
        active: progress.active,
        tiers,
        overallPercent: 0,
        centerLabel: progress.active ? "0%" : "Paused (0%)",
        ariaValueText: progress.active ? "Rendering" : "Paused at 0%",
        settled: false,
      };
    }
    case "progress": {
      return formatLiveRenderProgress(progress);
    }
  }
}

export function formatViewReadout(viewport: ViewportTelemetry): FormattedViewReadout {
  const { pose, width, height } = viewport;
  assert(
    Number.isFinite(pose.centerX) && Number.isFinite(pose.centerY),
    "Viewport pose center must be finite",
  );
  assert(Number.isFinite(pose.scaleInv) && pose.scaleInv > 0, "Viewport scaleInv must be positive");
  assert(Number.isFinite(pose.rotation), "Viewport pose rotation must be finite");
  assert(
    Number.isFinite(width) && width > 0 && Number.isFinite(height) && height > 0,
    "Viewport dimensions must be positive",
  );

  const span = pose.scaleInv * Math.sqrt(width * height);
  assert(Number.isFinite(span) && span > 0, "Viewport span must be finite and positive");
  const scaleLabel = formatScale(span);
  const decimals = computeCoordinateDecimals(span);
  const centerLabel = formatComplexCenter(pose.centerX, pose.centerY, decimals);
  const rotationLabel = formatRotationDegrees(pose.rotation);
  const resolutionLabel = `${Math.round(width).toString()} × ${Math.round(height).toString()}`;

  return {
    centerLabel,
    scaleLabel,
    rotationLabel,
    resolutionLabel,
  };
}

function formatLiveRenderProgress(progress: LiveRenderProgress): FormattedRenderProgress {
  assert(progress.passProgress.length === PASS_COUNT, "passProgress must match Rust PASS_COUNT");
  const { tiers, weightedDone, weightedTotal } = buildPassTiers(
    progress.enabledPasses,
    progress.passProgress,
  );
  const highestTier = tiers.at(-1);
  assert(
    highestTier !== undefined && weightedTotal > 0,
    "Non-zero enabledPasses must produce at least one pass tier",
  );
  const settled = !progress.active && progress.completedPasses === progress.enabledPasses;
  const overallPercent = computeOverallPercent(settled, weightedDone, weightedTotal);
  const centerLabel = formatCenterLabel(progress.active, settled, overallPercent);
  const ariaValueText = formatAriaValueText(progress, settled, highestTier.label, overallPercent);

  return {
    active: progress.active,
    tiers,
    overallPercent,
    centerLabel,
    ariaValueText,
    settled,
  };
}

function buildEmptyPassTiers(enabledPasses: number): readonly PassProgressTier[] {
  const tiers: PassProgressTier[] = [];
  for (let passIndex = 0; passIndex < PASS_COUNT; passIndex += 1) {
    if ((enabledPasses & (1 << passIndex)) === 0) {
      continue;
    }
    const spec = PASS_SPECS[passIndex];
    assert(spec !== undefined, "Pass specification missing for enabled pass");
    tiers.push({ label: spec.label, ratio: 0, percent: 0 });
  }
  return tiers;
}

function buildPassTiers(
  enabledPasses: number,
  passProgress: readonly number[],
): {
  readonly tiers: readonly PassProgressTier[];
  readonly weightedDone: number;
  readonly weightedTotal: number;
} {
  const tiers: PassProgressTier[] = [];
  let weightedDone = 0;
  let weightedTotal = 0;
  for (let passIndex = 0; passIndex < PASS_COUNT; passIndex += 1) {
    if ((enabledPasses & (1 << passIndex)) === 0) {
      continue;
    }
    const spec = PASS_SPECS[passIndex];
    assert(spec !== undefined, "Pass specification missing for enabled pass");
    const raw = passProgress[passIndex];
    assert(
      raw !== undefined && Number.isInteger(raw) && raw >= 0 && raw <= FULL_PASS_PROGRESS,
      "Pass progress byte must be an integer in 0..=255",
    );
    const ratio = raw / FULL_PASS_PROGRESS;
    const percent =
      raw === FULL_PASS_PROGRESS ? 100 : Math.min(99, Math.floor((raw * 100) / FULL_PASS_PROGRESS));
    tiers.push({ label: spec.label, ratio, percent });
    weightedDone += spec.sampleWeight * ratio;
    weightedTotal += spec.sampleWeight;
  }
  return { tiers, weightedDone, weightedTotal };
}

function computeOverallPercent(
  settled: boolean,
  weightedDone: number,
  weightedTotal: number,
): number {
  if (settled) {
    return 100;
  }
  return Math.min(99, Math.floor((weightedDone / weightedTotal) * 100));
}

function formatCenterLabel(active: boolean, settled: boolean, overallPercent: number): string {
  if (settled) {
    return "";
  }
  if (!active) {
    return `Paused (${overallPercent.toString()}%)`;
  }
  return `${overallPercent.toString()}%`;
}

function formatAriaValueText(
  progress: LiveRenderProgress,
  settled: boolean,
  highestLabel: string,
  overallPercent: number,
): string {
  if (settled) {
    return `Ready at ${highestLabel}`;
  }
  if (!progress.active) {
    return `Paused at ${overallPercent.toString()}%`;
  }
  return `${overallPercent.toString()}% — ${formatActiveMilestoneLabel(progress)}`;
}

function formatActiveMilestoneLabel(progress: LiveRenderProgress): string {
  const activeSpec = PASS_SPECS[progress.passIndex];
  assert(activeSpec !== undefined, "Active passIndex out of bounds");
  const highestCompleted = findHighestPassIndex(progress.completedPasses);
  if (progress.passIndex > NATIVE_RESOLUTION_PASS_INDEX && highestCompleted !== undefined) {
    return `Refining ${activeSpec.label}`;
  }
  if (highestCompleted === undefined || highestCompleted >= progress.passIndex) {
    return `Rendering ${activeSpec.label}`;
  }
  const completedSpec = PASS_SPECS[highestCompleted];
  assert(completedSpec !== undefined, "Completed passIndex out of bounds");
  return `${completedSpec.label} → ${activeSpec.label}`;
}

function findHighestPassIndex(mask: number): number | undefined {
  for (let passIndex = PASS_COUNT - 1; passIndex >= 0; passIndex -= 1) {
    if ((mask & (1 << passIndex)) !== 0) {
      return passIndex;
    }
  }
  return undefined;
}

function formatScale(span: number): string {
  if (span < SCIENTIFIC_LOWER_BOUND || span >= SCIENTIFIC_UPPER_BOUND) {
    return formatScientificSuperscript(span);
  }
  if (span >= 100) {
    return Math.round(span).toString();
  }
  if (span >= 10) {
    return span.toFixed(1);
  }
  if (span >= 1) {
    return span.toFixed(2);
  }
  return span.toFixed(3);
}

function formatScientificSuperscript(value: number): string {
  const [mantissa = "", exponent = ""] = value.toExponential(1).split("e");
  const normalizedExponent = exponent.startsWith("+") ? exponent.slice(1) : exponent;
  return `${mantissa}×10${toSuperscript(normalizedExponent)}`;
}

function toSuperscript(text: string): string {
  let out = "";
  for (const char of text) {
    if (char === "-") {
      out += SUPERSCRIPT_MINUS;
    } else {
      const code = char.codePointAt(0);
      const mapped = code !== undefined ? SUPERSCRIPT_DIGITS[code - ZERO_CHAR_CODE] : undefined;
      out += mapped ?? char;
    }
  }
  return out;
}

function computeCoordinateDecimals(span: number): number {
  const adaptive = Math.ceil(-Math.log10(span)) + 2;
  return Math.max(MIN_COORDINATE_DECIMALS, Math.min(MAX_COORDINATE_DECIMALS, adaptive));
}

function formatComplexCenter(centerX: number, centerY: number, decimals: number): string {
  const real = formatSignedFixed(centerX, decimals);
  const imaginary = formatSignedFixed(centerY, decimals);
  if (imaginary.startsWith("-")) {
    return `${real} - ${imaginary.slice(1)}i`;
  }
  return `${real} + ${imaginary}i`;
}

function formatRotationDegrees(rotationRadians: number): string {
  return `${formatSignedFixed(rotationRadians * DEGREES_PER_RADIAN, 1)}°`;
}

function formatSignedFixed(value: number, decimals: number): string {
  const formatted = value.toFixed(decimals);
  return /^-(?:0(?:\.0+)?)$/u.test(formatted) ? formatted.slice(1) : formatted;
}
