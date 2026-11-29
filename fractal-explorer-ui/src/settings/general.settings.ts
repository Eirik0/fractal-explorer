import { type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Message from "../message.types.ts";
import { type Viewport } from "../viewport.ts";
import { createCheckboxSettingRow, createColorSettingRow, createSliderSettingRows } from "./ui.utils.ts";

const DEFAULT_OPACITY = 40;
const DEFAULT_BG_COLOR = "#1e1e1e";
const DEFAULT_FG_COLOR = "#ffffff";

export class GeneralSettings {
  private readonly worker_: Worker;
  private renderIndicator_ = true;
  private splitIndicator_ = true;

  constructor(worker: Worker, viewport: Viewport) {
    this.worker_ = worker;

    const panelThemeSettings = document.querySelector<HTMLFieldSetElement>("#panel-theme-settings");
    const displaySettings = document.querySelector<HTMLFieldSetElement>("#display-settings");
    const overlaySettings = document.querySelector<HTMLFieldSetElement>("#overlay-settings");

    assert(
      panelThemeSettings && displaySettings && overlaySettings,
      "Required general settings elements not found in the DOM",
    );

    this.mountPanelThemeSettings_(panelThemeSettings);
    this.mountDisplaySettings_(displaySettings, viewport);
    this.mountOverlaySettings_(overlaySettings);
  }

  private mountPanelThemeSettings_(container: HTMLFieldSetElement): void {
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

  private mountDisplaySettings_(container: HTMLFieldSetElement, viewport: Viewport): void {
    const highDpiRow = createCheckboxSettingRow("HiDPI (Native Pixels):", viewport.isHighDpi_(), checked => {
      viewport.setHighDpi_(checked);
    });

    container.append(highDpiRow);
  }

  private mountOverlaySettings_(container: HTMLFieldSetElement): void {
    const renderIndicatorRow = createCheckboxSettingRow("Render Indicator:", this.renderIndicator_, checked => {
      this.renderIndicator_ = checked;
      this.sendIndicatorSettings_();
    });

    const splitIndicatorRow = createCheckboxSettingRow("Split Indicator:", this.splitIndicator_, checked => {
      this.splitIndicator_ = checked;
      this.sendIndicatorSettings_();
    });

    container.append(renderIndicatorRow, splitIndicatorRow);
  }

  private sendIndicatorSettings_(): void {
    const message: WorkerMessage = {
      type: Message.INDICATOR_SETTINGS,
      renderIndicator: this.renderIndicator_,
      splitIndicator: this.splitIndicator_,
    };
    this.worker_.postMessage(message);
  }
}
