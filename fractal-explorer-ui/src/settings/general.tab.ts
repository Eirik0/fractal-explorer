import { type ThreadConfig, type WorkerMessage } from "../api";
import { assert } from "../assert";
import * as Message from "../message.types";
import { createCheckboxSettingRow, createColorSettingRow, createSliderSettingRows } from "./ui.utils";

export class GeneralTabSettings {
  private threads_: number;
  private renderIndicator_: boolean;
  private opacity_ = 40;
  private bgColor_ = "#1e1e1e";
  private fgColor_ = "#ffffff";

  constructor(
    private readonly worker_: Worker,
    threads: ThreadConfig,
    renderIndicator: boolean,
  ) {
    this.threads_ = threads.threadCount;
    this.renderIndicator_ = renderIndicator;

    const uiSettings = document.querySelector<HTMLDivElement>("#ui-settings");
    const performanceSettings = document.querySelector<HTMLDivElement>("#performance-settings");

    assert(uiSettings && performanceSettings, "Required general settings elements not found in the DOM");

    const opacityRows = createSliderSettingRows("Opacity:", "0", "100", "1", this.opacity_, Number.parseInt, parsed => {
      this.opacity_ = parsed;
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

    const indicatorRow = createCheckboxSettingRow("Render Indicator:", this.renderIndicator_, checked => {
      this.renderIndicator_ = checked;
      this.sendIndicatorSettings_();
    });

    const threadRows = createSliderSettingRows(
      "Threads:",
      "1",
      threads.maxThreads.toString(),
      "1",
      this.threads_,
      Number.parseInt,
      parsed => {
        if (parsed < 1 || parsed > threads.maxThreads) return;
        this.threads_ = parsed;
        this.sendThreadSettings_();
      },
    );

    uiSettings.append(...opacityRows, bgColorRow, fgColorRow);
    performanceSettings.append(...threadRows, indicatorRow);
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
