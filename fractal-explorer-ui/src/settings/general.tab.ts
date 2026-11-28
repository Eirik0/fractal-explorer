import { type ThreadConfig, type WorkerMessage } from "../api";
import { assert } from "../assert";
import * as Message from "../message.types";
import { type Viewport } from "../viewport";
import { createCheckboxSettingRow, createColorSettingRow, createSliderSettingRows } from "./ui.utils";

export class GeneralTabSettings {
  private threads_: number;
  private renderIndicator_ = true;
  private splitIndicator_ = true;
  private opacity_ = 40;
  private bgColor_ = "#1e1e1e";
  private fgColor_ = "#ffffff";

  constructor(
    private readonly worker_: Worker,
    viewport: Viewport,
    threads: ThreadConfig,
  ) {
    this.threads_ = threads.threadCount;

    const uiSettings = document.querySelector<HTMLDivElement>("#ui-settings");
    const performanceSettings = document.querySelector<HTMLDivElement>("#performance-settings");

    assert(uiSettings && performanceSettings, "Required general settings elements not found in the DOM");

    const opacityRows = createSliderSettingRows("Opacity:", 0, 100, 1, this.opacity_, value => {
      this.opacity_ = value;
      this.applyOpacity_();
    });

    const bgColorRow = createColorSettingRow("Background:", this.bgColor_, value => {
      this.bgColor_ = value;
      this.applyColors_();
    });

    const fgColorRow = createColorSettingRow("Text:", this.fgColor_, value => {
      this.fgColor_ = value;
      this.applyColors_();
    });

    const highDpiRow = createCheckboxSettingRow("HiDPI (Native Pixels):", viewport.isHighDpi_(), checked => {
      viewport.setHighDpi_(checked);
    });

    const renderIndicatorRow = createCheckboxSettingRow("Render Indicator:", this.renderIndicator_, checked => {
      this.renderIndicator_ = checked;
      this.sendIndicatorSettings_();
    });

    const splitIndicatorRow = createCheckboxSettingRow("Split Indicator:", this.splitIndicator_, checked => {
      this.splitIndicator_ = checked;
      this.sendIndicatorSettings_();
    });

    const threadRows = createSliderSettingRows("Threads:", 1, threads.maxThreads, 1, this.threads_, value => {
      this.threads_ = value;
      this.sendThreadSettings_();
    });

    uiSettings.append(...opacityRows, bgColorRow, fgColorRow, highDpiRow);
    performanceSettings.append(...threadRows, renderIndicatorRow, splitIndicatorRow);
  }

  private sendThreadSettings_() {
    const message: WorkerMessage = {
      type: Message.THREAD_SETTINGS,
      threadCount: this.threads_,
    };
    this.worker_.postMessage(message);
  }

  private sendIndicatorSettings_() {
    const message: WorkerMessage = {
      type: Message.INDICATOR_SETTINGS,
      renderIndicator: this.renderIndicator_,
      splitIndicator: this.splitIndicator_,
    };
    this.worker_.postMessage(message);
  }

  private applyColors_() {
    document.documentElement.style.setProperty("--color-bg-base", this.bgColor_);
    document.documentElement.style.setProperty("--color-fg", this.fgColor_);
  }

  private applyOpacity_() {
    document.documentElement.style.setProperty("--color-bg-opacity", `${this.opacity_.toString()}%`);
  }
}
