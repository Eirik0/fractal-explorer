import { type AppStateStore, type AppStateView } from "../../core_protocol/app_state.ts";
import {
  type AppStateSnapshot,
  MAX_PANEL_BLUR_PX,
  MAX_PANEL_BORDER_OPACITY,
  MAX_PANEL_OPACITY,
  MAX_PANEL_TEXT_SHADOW_OPACITY,
  MIN_PANEL_BLUR_PX,
  MIN_PANEL_BORDER_OPACITY,
  MIN_PANEL_OPACITY,
  MIN_PANEL_TEXT_SHADOW_OPACITY,
  type PanelThemeState,
} from "../../core_protocol/app_state_api.ts";
import { assert } from "../../core_protocol/assert.ts";
import { type Viewport } from "../viewport.ts";
import {
  type SliderControl,
  createCheckboxSettingRow,
  createColorSettingRow,
  createSliderSetting,
} from "./controls_dom.ts";

type NumericThemeKey = "opacity" | "blurPx" | "textShadowOpacity" | "borderOpacity";

interface PanelThemeSliderSpec {
  readonly key: NumericThemeKey;
  readonly label: string;
  readonly min: number;
  readonly max: number;
  readonly cssVar: string;
  readonly unit: string;
}

interface BoundThemeSlider {
  readonly spec: PanelThemeSliderSpec;
  readonly control: SliderControl;
}

const PANEL_THEME_SLIDERS: readonly PanelThemeSliderSpec[] = [
  {
    key: "opacity",
    label: "Opacity:",
    min: MIN_PANEL_OPACITY,
    max: MAX_PANEL_OPACITY,
    cssVar: "--color-bg-opacity",
    unit: "%",
  },
  {
    key: "blurPx",
    label: "Blur (px):",
    min: MIN_PANEL_BLUR_PX,
    max: MAX_PANEL_BLUR_PX,
    cssVar: "--panel-blur",
    unit: "px",
  },
  {
    key: "textShadowOpacity",
    label: "Text Shadow:",
    min: MIN_PANEL_TEXT_SHADOW_OPACITY,
    max: MAX_PANEL_TEXT_SHADOW_OPACITY,
    cssVar: "--panel-text-shadow-opacity",
    unit: "%",
  },
  {
    key: "borderOpacity",
    label: "Border:",
    min: MIN_PANEL_BORDER_OPACITY,
    max: MAX_PANEL_BORDER_OPACITY,
    cssVar: "--panel-border-opacity",
    unit: "%",
  },
];

export function mountGeneralSettings(
  store: AppStateStore,
  viewport: Viewport,
  signal: AbortSignal,
): AppStateView {
  const panelThemeSettings = document.querySelector<HTMLFieldSetElement>("#panel-theme-settings");
  const displaySettings = document.querySelector<HTMLFieldSetElement>("#display-settings");

  assert(
    panelThemeSettings && displaySettings,
    "Required general settings elements not found in the DOM",
  );

  const syncTheme = mountPanelThemeSettings(panelThemeSettings, store, signal);
  const highDpiControl = createCheckboxSettingRow(
    "HiDPI (Native Pixels):",
    store.getSnapshot().highDpi,
    checked => {
      store.setHighDpi(checked);
    },
    signal,
  );
  displaySettings.append(highDpiControl.element);

  return {
    sync: (state: AppStateSnapshot): void => {
      syncTheme(state.panelTheme);
      highDpiControl.sync(state.highDpi);
      viewport.setHighDpi(state.highDpi);
    },
  };
}

function mountPanelThemeSettings(
  container: HTMLFieldSetElement,
  store: AppStateStore,
  signal: AbortSignal,
): (theme: PanelThemeState) => void {
  const initial = store.getSnapshot().panelTheme;
  const sliders: readonly BoundThemeSlider[] = PANEL_THEME_SLIDERS.map(spec => ({
    spec,
    control: createSliderSetting(
      spec.label,
      { min: spec.min, max: spec.max, step: 1 },
      initial[spec.key],
      value => {
        store.setPanelTheme({ [spec.key]: value });
      },
      signal,
    ),
  }));
  const backgroundColorControl = createColorSettingRow(
    "Background:",
    initial.background,
    background => {
      store.setPanelTheme({ background });
    },
    signal,
  );
  const foregroundColorControl = createColorSettingRow(
    "Text:",
    initial.foreground,
    foreground => {
      store.setPanelTheme({ foreground });
    },
    signal,
  );
  container.append(
    ...sliders.map(slider => slider.control.element),
    backgroundColorControl.element,
    foregroundColorControl.element,
  );

  let appliedTheme: PanelThemeState | undefined = undefined;

  return (theme: PanelThemeState): void => {
    for (const slider of sliders) {
      slider.control.sync(theme[slider.spec.key]);
    }
    backgroundColorControl.sync(theme.background);
    foregroundColorControl.sync(theme.foreground);
    applyPanelThemeCssVars(theme, appliedTheme);
    appliedTheme = theme;
  };
}

function applyPanelThemeCssVars(
  next: PanelThemeState,
  previous: PanelThemeState | undefined,
): void {
  const rootStyle = document.documentElement.style;
  for (const spec of PANEL_THEME_SLIDERS) {
    const value = next[spec.key];
    if (previous?.[spec.key] !== value) {
      rootStyle.setProperty(spec.cssVar, `${value.toString()}${spec.unit}`);
    }
  }
  if (previous?.background !== next.background) {
    rootStyle.setProperty("--color-bg-base", next.background);
  }
  if (previous?.foreground !== next.foreground) {
    rootStyle.setProperty("--color-fg", next.foreground);
  }
}
