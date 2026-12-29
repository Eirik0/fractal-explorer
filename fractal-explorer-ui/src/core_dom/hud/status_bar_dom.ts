import { assert } from "../../core_protocol/assert.ts";
import { type FormattedRenderProgress, type PassProgressTier } from "./render_status_format.ts";
import {
  type PersistentActionNotice,
  type StatusAlertsDom,
  createStatusAlertsDom,
} from "./status_alerts_dom.ts";

export const STATUS_SETTLE_HOLD_MS = 600;

const MIN_TIER_HEIGHT_PERCENT = 5;
const MAX_TIER_HEIGHT_PERCENT = 100;
const MIN_TIER_HUE_DEGREES = 4;
const TIER_HUE_SPAN_DEGREES = 140;
const TIER_HUE_GAMMA = 1.08;
const FIRST_TIER_ALPHA_PERCENT = 92;
const MIN_OVERLAY_TIER_ALPHA_PERCENT = 72;
const OVERLAY_TIER_ALPHA_SPAN_PERCENT = 16;
const TAIL_ALPHA_RATIO = 0.72;

export interface StatusBarOptions {
  readonly onActionClick?: (() => void) | undefined;
  readonly scheduleTimeout?: ((callback: () => void, delayMs: number) => number) | undefined;
  readonly cancelTimeout?: ((id: number) => void) | undefined;
}

export interface StatusBarDom {
  readonly element: HTMLDivElement;
  readonly actionNotice: PersistentActionNotice;
  readonly showDismissibleNotice: (text: string) => void;
  readonly showToast: (text: string) => void;
  readonly setRenderStatus: (progress: FormattedRenderProgress) => void;
  readonly dispose: () => void;
}

interface ProgressTierFill {
  readonly element: HTMLDivElement;
  progressText: string;
  empty: boolean;
}

interface StatusBarElements {
  readonly root: HTMLDivElement;
  readonly bar: HTMLDivElement;
  readonly meter: HTMLDivElement;
  readonly tiers: HTMLDivElement;
  readonly percent: HTMLSpanElement;
}

type RenderActivityState = "none" | "idle" | "active";

export function createStatusBarDom(options?: StatusBarOptions): StatusBarDom {
  return new StatusBarView(options);
}

class StatusBarView implements StatusBarDom {
  public readonly element: HTMLDivElement;
  public readonly actionNotice: PersistentActionNotice;

  readonly #alerts: StatusAlertsDom;
  readonly #elements: StatusBarElements;
  readonly #scheduleTimeout: (callback: () => void, delayMs: number) => number;
  readonly #cancelTimeout: (id: number) => void;

  #renderState: RenderActivityState = "none";
  #settled = false;
  #settleHideTimer: number | undefined = undefined;
  #tierFills: readonly ProgressTierFill[] = [];
  #lastAriaValueNow = "0";
  #lastAriaValueText = "Rendering";
  #lastPercentHidden = false;

  constructor(options?: StatusBarOptions) {
    this.#scheduleTimeout =
      options?.scheduleTimeout ?? ((callback, delayMs) => globalThis.setTimeout(callback, delayMs));
    this.#cancelTimeout =
      options?.cancelTimeout
      ?? (id => {
        globalThis.clearTimeout(id);
      });
    this.#alerts = createStatusAlertsDom({
      onActionClick: options?.onActionClick,
      onVisibilityChange: () => {
        this.#syncBarVisibility();
      },
      scheduleTimeout: this.#scheduleTimeout,
      cancelTimeout: this.#cancelTimeout,
    });
    this.#elements = buildStatusBarElements(this.#alerts);
    this.element = this.#elements.root;
    this.actionNotice = this.#alerts.actionNotice;
  }

  public showDismissibleNotice(text: string): void {
    this.#alerts.showDismissibleNotice(text);
  }

  public showToast(text: string): void {
    this.#alerts.showToast(text);
  }

  public setRenderStatus(progress: FormattedRenderProgress): void {
    const isActive = progress.active;
    const wasActive = this.#renderState === "active";
    this.#renderState = isActive ? "active" : "idle";
    this.#elements.meter.classList.remove("hidden");
    this.#syncBarVisibility();

    this.#syncProgressTiers(progress.tiers);
    const nextValueNow = progress.overallPercent.toString();
    if (this.#lastAriaValueNow !== nextValueNow) {
      this.#lastAriaValueNow = nextValueNow;
      this.#elements.meter.setAttribute("aria-valuenow", nextValueNow);
    }
    if (this.#lastAriaValueText !== progress.ariaValueText) {
      this.#lastAriaValueText = progress.ariaValueText;
      this.#elements.meter.setAttribute("aria-valuetext", progress.ariaValueText);
    }
    setTextIfChanged(this.#elements.percent, progress.centerLabel);
    const hidePercent = progress.centerLabel.length === 0;
    if (this.#lastPercentHidden !== hidePercent) {
      this.#lastPercentHidden = hidePercent;
      this.#elements.percent.classList.toggle("hidden", hidePercent);
    }
    this.#syncAutoHide(progress.settled);
    this.#syncProgressAnnouncement(wasActive, isActive, progress);
  }

  public dispose(): void {
    this.#clearSettleHideTimer();
    this.#alerts.dispose();
    this.#elements.root.remove();
  }

  #syncBarVisibility(): void {
    const visible = this.#renderState !== "none" || this.#alerts.hasVisibleAlert();
    this.#elements.bar.classList.toggle("hidden", !visible);
  }

  #syncAutoHide(settled: boolean): void {
    if (!settled) {
      this.#settled = false;
      this.#clearSettleHideTimer();
      this.#elements.meter.classList.remove("auto-hidden");
      return;
    }
    if (this.#settled) {
      return;
    }
    this.#settled = true;
    this.#clearSettleHideTimer();
    this.#elements.meter.classList.remove("auto-hidden");
    this.#settleHideTimer = this.#scheduleTimeout(() => {
      this.#settleHideTimer = undefined;
      this.#elements.meter.classList.add("auto-hidden");
    }, STATUS_SETTLE_HOLD_MS);
  }

  #clearSettleHideTimer(): void {
    if (this.#settleHideTimer !== undefined) {
      this.#cancelTimeout(this.#settleHideTimer);
      this.#settleHideTimer = undefined;
    }
  }

  #syncProgressTiers(tiers: readonly PassProgressTier[]): void {
    if (this.#tierFills.length !== tiers.length) {
      this.#tierFills = rebuildProgressTiers(this.#elements.tiers, tiers.length);
    }
    for (let index = 0; index < tiers.length; index += 1) {
      const tier = tiers[index];
      const fill = this.#tierFills[index];
      assert(tier !== undefined && fill !== undefined, "Progress tier fills must match tier count");
      const progressText = `${(tier.ratio * 100).toFixed(1)}%`;
      if (fill.progressText !== progressText) {
        fill.progressText = progressText;
        fill.element.style.setProperty("--tier-progress", progressText);
      }
      const isEmpty = tier.ratio <= 0;
      if (fill.empty !== isEmpty) {
        fill.empty = isEmpty;
        fill.element.classList.toggle("empty", isEmpty);
      }
    }
  }

  #syncProgressAnnouncement(
    wasActive: boolean,
    isActive: boolean,
    formatted: { readonly settled: boolean; readonly ariaValueText: string },
  ): void {
    if (!wasActive && isActive) {
      this.#alerts.clearProgressAnnouncement();
      return;
    }
    if (wasActive && formatted.settled) {
      this.#alerts.announceProgress(formatted.ariaValueText);
    }
  }
}

function setTextIfChanged(element: HTMLElement, text: string): void {
  if (element.textContent !== text) {
    element.textContent = text;
  }
}

function buildStatusBarElements(alerts: StatusAlertsDom): StatusBarElements {
  const root = document.createElement("div");
  root.classList.add("status-bar-root");

  const bar = document.createElement("div");
  bar.id = "status-bar";
  bar.classList.add("status-bar", "hidden");
  bar.setAttribute("role", "region");
  bar.setAttribute("aria-label", "Render status");

  const meterGroup = buildMeterElements();
  bar.append(alerts.element, meterGroup.meter);
  root.append(alerts.liveRegion, bar);

  return {
    root,
    bar,
    ...meterGroup,
  };
}

function buildMeterElements(): {
  readonly meter: HTMLDivElement;
  readonly tiers: HTMLDivElement;
  readonly percent: HTMLSpanElement;
} {
  const meter = document.createElement("div");
  meter.classList.add("ui-panel", "status-bar-meter", "hidden");
  meter.setAttribute("role", "progressbar");
  meter.setAttribute("aria-label", "Render progress");
  meter.setAttribute("aria-valuemin", "0");
  meter.setAttribute("aria-valuemax", "100");
  meter.setAttribute("aria-valuenow", "0");
  meter.setAttribute("aria-valuetext", "Rendering");

  const tiers = document.createElement("div");
  tiers.classList.add("status-bar-tiers");
  tiers.setAttribute("aria-hidden", "true");

  const percent = document.createElement("span");
  percent.classList.add("status-bar-percent");
  percent.textContent = "Rendering…";
  meter.append(tiers, percent);
  return { meter, tiers, percent };
}

function rebuildProgressTiers(
  container: HTMLDivElement,
  count: number,
): readonly ProgressTierFill[] {
  const fills: ProgressTierFill[] = [];
  for (let index = 0; index < count; index += 1) {
    const element = document.createElement("div");
    element.classList.add("status-bar-tier", "empty");
    const geometry = computeTierVisual(index, count);
    element.style.setProperty("--tier-height", `${geometry.heightPercent.toFixed(2)}%`);
    element.style.setProperty("--tier-hue", geometry.hueDegrees.toFixed(0));
    element.style.setProperty("--tier-alpha", `${geometry.alphaPercent.toFixed(0)}%`);
    element.style.setProperty("--tier-tail-alpha", `${geometry.tailAlphaPercent.toFixed(0)}%`);
    element.style.setProperty("--tier-progress", "0.0%");
    fills.push({ element, progressText: "0.0%", empty: true });
  }
  container.replaceChildren(...fills.map(fill => fill.element));
  return fills;
}

function computeTierVisual(
  index: number,
  count: number,
): {
  readonly heightPercent: number;
  readonly hueDegrees: number;
  readonly alphaPercent: number;
  readonly tailAlphaPercent: number;
} {
  const normalized = count <= 1 ? 1 : index / (count - 1);
  const heightPercent =
    count <= 1
      ? MAX_TIER_HEIGHT_PERCENT
      : MIN_TIER_HEIGHT_PERCENT * (MAX_TIER_HEIGHT_PERCENT / MIN_TIER_HEIGHT_PERCENT) ** normalized;
  const hueDegrees = MIN_TIER_HUE_DEGREES + normalized ** TIER_HUE_GAMMA * TIER_HUE_SPAN_DEGREES;
  const alphaPercent =
    index === 0 && count > 1
      ? FIRST_TIER_ALPHA_PERCENT
      : MIN_OVERLAY_TIER_ALPHA_PERCENT + normalized * OVERLAY_TIER_ALPHA_SPAN_PERCENT;
  const tailAlphaPercent = alphaPercent * TAIL_ALPHA_RATIO;
  return { heightPercent, hueDegrees, alphaPercent, tailAlphaPercent };
}
