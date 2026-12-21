import { type AppStateStore, type AppStateView } from "../../core_protocol/app_state.ts";
import { type AppStateSnapshot } from "../../core_protocol/app_state_api.ts";
import { assert } from "../../core_protocol/assert.ts";
import {
  type IndicatorSettings,
  MAX_OVERLAY_FADE_MS,
  MIN_OVERLAY_FADE_MS,
  OVERLAY_COLOR_MONOCHROME,
  OVERLAY_COLOR_PASS,
  OVERLAY_COLOR_THREAD,
  type OverlayColorMode,
} from "../../core_protocol/transport_api.ts";
import {
  type CheckboxControl,
  createCheckboxSettingRow,
  createSelectSetting,
  createSliderSetting,
} from "./controls_dom.ts";

const FADE_DURATION_INPUT_STEP_MS = 1;
const FADE_DURATION_SLIDER_STEP_MS = 50;

type BooleanIndicatorKey =
  | "renderIndicator"
  | "cursorTrails"
  | "activeRegions"
  | "splitIndicator"
  | "completionIndicator";

interface IndicatorToggleSpec {
  readonly key: BooleanIndicatorKey;
  readonly label: string;
  readonly fadeDependent: boolean;
}

const INDICATOR_TOGGLES: readonly IndicatorToggleSpec[] = [
  { key: "renderIndicator", label: "Render Indicator:", fadeDependent: false },
  { key: "cursorTrails", label: "Cursor Trails:", fadeDependent: true },
  { key: "activeRegions", label: "Active Regions:", fadeDependent: false },
  { key: "splitIndicator", label: "Split Indicator:", fadeDependent: true },
  { key: "completionIndicator", label: "Completion Indicator:", fadeDependent: true },
];

const COLOR_MODE_OPTIONS: readonly (readonly [OverlayColorMode, string])[] = [
  [OVERLAY_COLOR_MONOCHROME, "Monochrome"],
  [OVERLAY_COLOR_THREAD, "By Thread"],
  [OVERLAY_COLOR_PASS, "By Pass"],
];

interface BoundToggle {
  readonly key: BooleanIndicatorKey;
  readonly fadeDependent: boolean;
  readonly control: CheckboxControl;
}

export function mountOverlaySettings(store: AppStateStore, signal: AbortSignal): AppStateView {
  const overlaySettings = document.querySelector<HTMLFieldSetElement>("#overlay-settings");
  assert(overlaySettings, "Required overlay settings element not found in the DOM");

  const initial = store.getSnapshot().indicators;
  const toggles: readonly BoundToggle[] = INDICATOR_TOGGLES.map(spec => ({
    key: spec.key,
    fadeDependent: spec.fadeDependent,
    control: createCheckboxSettingRow(
      spec.label,
      initial[spec.key],
      checked => {
        store.setIndicators({ [spec.key]: checked });
      },
      signal,
    ),
  }));
  const colorModeControl = createSelectSetting(
    "Color Mode:",
    COLOR_MODE_OPTIONS,
    initial.colorMode,
    colorMode => {
      store.setIndicators({ colorMode });
    },
    signal,
  );
  const fadeDurationControl = createSliderSetting(
    "Fade Duration (ms):",
    {
      min: MIN_OVERLAY_FADE_MS,
      max: MAX_OVERLAY_FADE_MS,
      step: FADE_DURATION_INPUT_STEP_MS,
      sliderStep: FADE_DURATION_SLIDER_STEP_MS,
    },
    initial.fadeDurationMs,
    fadeDurationMs => {
      store.setIndicators({ fadeDurationMs });
    },
    signal,
  );

  overlaySettings.append(
    ...toggles.map(toggle => toggle.control.element),
    colorModeControl.element,
    fadeDurationControl.element,
  );
  syncOverlayControls(initial, toggles, colorModeControl, fadeDurationControl);

  return {
    sync: (state: AppStateSnapshot): void => {
      syncOverlayControls(state.indicators, toggles, colorModeControl, fadeDurationControl);
    },
  };
}

function syncOverlayControls(
  indicators: IndicatorSettings,
  toggles: readonly BoundToggle[],
  colorModeControl: { readonly sync: (value: OverlayColorMode) => void },
  fadeDurationControl: { readonly sync: (value: number) => void },
): void {
  const fadeDisabled = indicators.fadeDurationMs === 0;
  for (const toggle of toggles) {
    toggle.control.sync(indicators[toggle.key]);
    if (toggle.fadeDependent) {
      toggle.control.setDisabled(fadeDisabled);
    }
  }
  colorModeControl.sync(indicators.colorMode);
  fadeDurationControl.sync(indicators.fadeDurationMs);
}
