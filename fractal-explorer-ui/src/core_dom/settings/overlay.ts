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
  type SelectControl,
  type SliderControl,
  createCheckboxSettingRow,
  createSelectSetting,
  createSliderSetting,
} from "./controls_dom.ts";

const FADE_DURATION_INPUT_STEP_MS = 1;
const FADE_DURATION_SLIDER_STEP_MS = 50;

type BooleanIndicatorKey =
  | "highContrast"
  | "renderIndicator"
  | "cursorTrails"
  | "activeRegions"
  | "splitIndicator"
  | "completionIndicator";

interface IndicatorToggleSpec {
  readonly key: BooleanIndicatorKey;
  readonly label: string;
}

const OVERLAY_SETTING_TOGGLES: readonly IndicatorToggleSpec[] = [
  { key: "highContrast", label: "High Contrast:" },
  { key: "renderIndicator", label: "Render Indicator:" },
  { key: "activeRegions", label: "Active Regions:" },
];

const FADE_INDICATOR_TOGGLES: readonly IndicatorToggleSpec[] = [
  { key: "cursorTrails", label: "Cursor Trails:" },
  { key: "splitIndicator", label: "Split Indicator:" },
  { key: "completionIndicator", label: "Completion Indicator:" },
];

const COLOR_MODE_OPTIONS: readonly (readonly [OverlayColorMode, string])[] = [
  [OVERLAY_COLOR_MONOCHROME, "Monochrome"],
  [OVERLAY_COLOR_THREAD, "By Thread"],
  [OVERLAY_COLOR_PASS, "By Pass"],
];

interface BoundToggle {
  readonly key: BooleanIndicatorKey;
  readonly control: CheckboxControl;
}

export function mountOverlaySettings(store: AppStateStore, signal: AbortSignal): AppStateView {
  const overlaySettings = document.querySelector<HTMLFieldSetElement>("#overlay-settings");
  const fadeSettings = document.querySelector<HTMLFieldSetElement>("#overlay-fade-settings");
  assert(
    overlaySettings && fadeSettings,
    "Required overlay settings elements not found in the DOM",
  );

  const initial = store.getSnapshot().indicators;
  const colorModeControl = createSelectSetting(
    "Color Mode:",
    COLOR_MODE_OPTIONS,
    initial.colorMode,
    colorMode => {
      store.setIndicators({ colorMode });
    },
    signal,
  );
  const overlayToggles = bindToggleSpecs(OVERLAY_SETTING_TOGGLES, initial, store, signal);
  const fadeToggles = bindToggleSpecs(FADE_INDICATOR_TOGGLES, initial, store, signal);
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
    colorModeControl.element,
    ...overlayToggles.map(toggle => toggle.control.element),
  );
  fadeSettings.append(
    ...fadeToggles.map(toggle => toggle.control.element),
    fadeDurationControl.element,
  );
  syncOverlayControls(initial, overlayToggles, fadeToggles, colorModeControl, fadeDurationControl);

  return {
    sync: (state: AppStateSnapshot): void => {
      syncOverlayControls(
        state.indicators,
        overlayToggles,
        fadeToggles,
        colorModeControl,
        fadeDurationControl,
      );
    },
  };
}

function bindToggleSpecs(
  specs: readonly IndicatorToggleSpec[],
  initial: IndicatorSettings,
  store: AppStateStore,
  signal: AbortSignal,
): readonly BoundToggle[] {
  return specs.map(spec => ({
    key: spec.key,
    control: createCheckboxSettingRow(
      spec.label,
      initial[spec.key],
      checked => {
        store.setIndicators({ [spec.key]: checked });
      },
      signal,
    ),
  }));
}

function syncOverlayControls(
  indicators: IndicatorSettings,
  overlayToggles: readonly BoundToggle[],
  fadeToggles: readonly BoundToggle[],
  colorModeControl: SelectControl<OverlayColorMode>,
  fadeDurationControl: SliderControl,
): void {
  const fadeDisabled = indicators.fadeDurationMs === 0;
  for (const toggle of overlayToggles) {
    toggle.control.sync(indicators[toggle.key]);
  }
  for (const toggle of fadeToggles) {
    toggle.control.sync(indicators[toggle.key]);
    toggle.control.setDisabled(fadeDisabled);
  }
  colorModeControl.sync(indicators.colorMode);
  fadeDurationControl.sync(indicators.fadeDurationMs);
}
