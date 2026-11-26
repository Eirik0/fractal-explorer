import { type ServerInit, type WorkerMessage } from "../api";
import { assert } from "../assert";
import * as Message from "../message.types";
import { createColorSettingRow, createSliderSettingRows } from "./ui.utils";

export class GeneralTabSettings {
  private readonly performanceSettings_: HTMLDivElement;
  private opacity_ = 40;
  private bgColor_ = "#1e1e1e";
  private fgColor_ = "#ffffff";

  constructor(private readonly worker_: Worker) {
    const uiSettings = document.querySelector<HTMLDivElement>("#ui-settings");
    const performanceSettings = document.querySelector<HTMLDivElement>("#performance-settings");

    assert(uiSettings && performanceSettings, "Required general settings elements not found in the DOM");

    this.performanceSettings_ = performanceSettings;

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

    uiSettings.append(...opacityRows, bgColorRow, fgColorRow);
    this.worker_.addEventListener("message", this.handleWorkerMessage_);
  }

  private handleWorkerMessage_ = (event: MessageEvent) => {
    const message = event.data as ServerInit;
    this.initThreadSettings_(message.maxThreads);
  };

  private initThreadSettings_(maxThreads: number) {
    this.performanceSettings_.innerHTML = "";
    const threadRows = createSliderSettingRows(
      "Threads:",
      "1",
      maxThreads.toString(),
      "1",
      maxThreads,
      Number.parseInt,
      parsed => {
        if (parsed < 1 || parsed > maxThreads) return;
        this.sendThreadSettings_(parsed);
      },
    );
    this.performanceSettings_.append(...threadRows);
    this.performanceSettings_.classList.remove("hidden");
  }

  private sendThreadSettings_(threadCount: number) {
    const message: WorkerMessage = {
      type: Message.THREAD_SETTINGS,
      threadCount,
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
