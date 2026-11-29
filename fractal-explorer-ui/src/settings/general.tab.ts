import { type ThreadConfig, type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Message from "../message.types.ts";
import { type Viewport } from "../viewport.ts";
import { createCheckboxSettingRow, createColorSettingRow, createSliderSettingRows } from "./ui.utils.ts";

const DEFAULT_OPACITY = 40;
const DEFAULT_BG_COLOR = "#1e1e1e";
const DEFAULT_FG_COLOR = "#ffffff";

export class GeneralTabSettings {
  private readonly worker_: Worker;
  private renderIndicator_ = true;
  private splitIndicator_ = true;

  constructor(worker: Worker, viewport: Viewport, threads: ThreadConfig) {
    this.worker_ = worker;

    const uiSettings = document.querySelector<HTMLFieldSetElement>("#ui-settings");
    const performanceSettings = document.querySelector<HTMLFieldSetElement>("#performance-settings");

    assert(uiSettings && performanceSettings, "Required general settings elements not found in the DOM");

    this.mountUiSettings_(uiSettings, viewport);
    this.mountPerformanceSettings_(performanceSettings, threads);
  }

  private mountUiSettings_(container: HTMLFieldSetElement, viewport: Viewport): void {
    const opacityRows = createSliderSettingRows("Opacity:", [0, 100, 1], DEFAULT_OPACITY, value => {
      document.documentElement.style.setProperty("--color-bg-opacity", `${value.toString()}%`);
    });

    const bgColorRow = createColorSettingRow("Background:", DEFAULT_BG_COLOR, value => {
      document.documentElement.style.setProperty("--color-bg-base", value);
    });

    const fgColorRow = createColorSettingRow("Text:", DEFAULT_FG_COLOR, value => {
      document.documentElement.style.setProperty("--color-fg", value);
    });

    const highDpiRow = createCheckboxSettingRow("HiDPI (Native Pixels):", viewport.isHighDpi_(), checked => {
      viewport.setHighDpi_(checked);
    });

    container.append(...opacityRows, bgColorRow, fgColorRow, highDpiRow);
  }

  private mountPerformanceSettings_(container: HTMLFieldSetElement, threads: ThreadConfig): void {
    const renderIndicatorRow = createCheckboxSettingRow("Render Indicator:", this.renderIndicator_, checked => {
      this.renderIndicator_ = checked;
      this.sendIndicatorSettings_();
    });

    const splitIndicatorRow = createCheckboxSettingRow("Split Indicator:", this.splitIndicator_, checked => {
      this.splitIndicator_ = checked;
      this.sendIndicatorSettings_();
    });

    const threadRows = createSliderSettingRows("Threads:", [1, threads.maxThreads, 1], threads.threadCount, value => {
      this.sendThreadSettings_(value);
    });

    container.append(...threadRows, renderIndicatorRow, splitIndicatorRow);
  }

  private sendThreadSettings_(threadCount: number): void {
    const message: WorkerMessage = {
      type: Message.THREAD_SETTINGS,
      threadCount,
    };
    this.worker_.postMessage(message);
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
