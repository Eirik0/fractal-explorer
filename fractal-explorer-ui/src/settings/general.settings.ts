import { type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Message from "../message.types.ts";
import { type Viewport } from "../viewport.ts";
import { createCheckboxSettingRow, createColorSettingRow, createSliderSettingRows } from "./ui.utils.ts";

const DEFAULT_OPACITY = 40;
const DEFAULT_BG_COLOR = "#1e1e1e";
const DEFAULT_FG_COLOR = "#ffffff";

function mountPanelThemeSettings(container: HTMLFieldSetElement): void {
  const opacityRows = createSliderSettingRows("Opacity:", [0, 100, 1], DEFAULT_OPACITY, value => {
    document.documentElement.style.setProperty("--color-bg-opacity", `${value.toString()}%`);
  });

  const bgColorRow = createColorSettingRow("Background:", DEFAULT_BG_COLOR, value => {
    document.documentElement.style.setProperty("--color-bg-base", value);
  });

  const fgColorRow = createColorSettingRow("Text:", DEFAULT_FG_COLOR, value => {
    document.documentElement.style.setProperty("--color-fg", value);
  });

  container.append(...opacityRows, bgColorRow, fgColorRow);
}

function mountOverlaySettings(container: HTMLFieldSetElement, worker: Worker): void {
  let renderIndicator = true;
  let splitIndicator = true;

  const sendIndicatorSettings = (): void => {
    const message: WorkerMessage = {
      type: Message.INDICATOR_SETTINGS,
      renderIndicator,
      splitIndicator,
    };
    worker.postMessage(message);
  };

  const renderIndicatorRow = createCheckboxSettingRow("Render Indicator:", renderIndicator, checked => {
    renderIndicator = checked;
    sendIndicatorSettings();
  });

  const splitIndicatorRow = createCheckboxSettingRow("Split Indicator:", splitIndicator, checked => {
    splitIndicator = checked;
    sendIndicatorSettings();
  });

  container.append(renderIndicatorRow, splitIndicatorRow);
}

export function mountGeneralSettings(worker: Worker, viewport: Viewport): void {
  const panelThemeSettings = document.querySelector<HTMLFieldSetElement>("#panel-theme-settings");
  const displaySettings = document.querySelector<HTMLFieldSetElement>("#display-settings");
  const overlaySettings = document.querySelector<HTMLFieldSetElement>("#overlay-settings");

  assert(panelThemeSettings && displaySettings && overlaySettings, "Required general settings elements not found in the DOM");

  mountPanelThemeSettings(panelThemeSettings);
  displaySettings.append(
    createCheckboxSettingRow("HiDPI (Native Pixels):", viewport.isHighDpi_(), checked => {
      viewport.setHighDpi_(checked);
    }),
  );
  mountOverlaySettings(overlaySettings, worker);
}
