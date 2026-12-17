import { assert } from "../../core_protocol/assert.ts";
import { type Viewport } from "../viewport.ts";
import {
  createCheckboxSettingRow,
  createColorSettingRow,
  createSliderSetting,
} from "./controls_dom.ts";

const DEFAULT_OPACITY = 40;
const DEFAULT_BG_COLOR = "#1e1e1e";
const DEFAULT_FG_COLOR = "#ffffff";

export function mountGeneralSettings(viewport: Viewport): void {
  const panelThemeSettings = document.querySelector<HTMLFieldSetElement>("#panel-theme-settings");
  const displaySettings = document.querySelector<HTMLFieldSetElement>("#display-settings");

  assert(
    panelThemeSettings && displaySettings,
    "Required general settings elements not found in the DOM",
  );

  mountPanelThemeSettings(panelThemeSettings);
  displaySettings.append(
    createCheckboxSettingRow("HiDPI (Native Pixels):", viewport.isHighDpi(), checked => {
      viewport.setHighDpi(checked);
    }),
  );
}

function mountPanelThemeSettings(container: HTMLFieldSetElement): void {
  const opacitySetting = createSliderSetting("Opacity:", [0, 100, 1], DEFAULT_OPACITY, value => {
    document.documentElement.style.setProperty("--color-bg-opacity", `${value.toString()}%`);
  });

  const bgColorRow = createColorSettingRow("Background:", DEFAULT_BG_COLOR, value => {
    document.documentElement.style.setProperty("--color-bg-base", value);
  });

  const fgColorRow = createColorSettingRow("Text:", DEFAULT_FG_COLOR, value => {
    document.documentElement.style.setProperty("--color-fg", value);
  });

  container.append(opacitySetting, bgColorRow, fgColorRow);
}
