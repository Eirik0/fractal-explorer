import { type AppStateStore, type AppStateView } from "../../core_protocol/app_state.ts";
import {
  type AppStateSnapshot,
  MAX_PANEL_OPACITY,
  MIN_PANEL_OPACITY,
  type PanelThemeState,
} from "../../core_protocol/app_state_api.ts";
import { assert } from "../../core_protocol/assert.ts";
import { type Viewport } from "../viewport.ts";
import {
  createCheckboxSettingRow,
  createColorSettingRow,
  createSliderSetting,
} from "./controls_dom.ts";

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
  const opacityControl = createSliderSetting(
    "Opacity:",
    { min: MIN_PANEL_OPACITY, max: MAX_PANEL_OPACITY, step: 1 },
    initial.opacity,
    opacity => {
      store.setPanelTheme({ opacity });
    },
    signal,
  );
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
    opacityControl.element,
    backgroundColorControl.element,
    foregroundColorControl.element,
  );

  let appliedOpacity: number | undefined = undefined;
  let appliedBackground: string | undefined = undefined;
  let appliedForeground: string | undefined = undefined;

  return (theme: PanelThemeState): void => {
    opacityControl.sync(theme.opacity);
    backgroundColorControl.sync(theme.background);
    foregroundColorControl.sync(theme.foreground);
    if (appliedOpacity !== theme.opacity) {
      appliedOpacity = theme.opacity;
      document.documentElement.style.setProperty(
        "--color-bg-opacity",
        `${theme.opacity.toString()}%`,
      );
    }
    if (appliedBackground !== theme.background) {
      appliedBackground = theme.background;
      document.documentElement.style.setProperty("--color-bg-base", theme.background);
    }
    if (appliedForeground !== theme.foreground) {
      appliedForeground = theme.foreground;
      document.documentElement.style.setProperty("--color-fg", theme.foreground);
    }
  };
}
