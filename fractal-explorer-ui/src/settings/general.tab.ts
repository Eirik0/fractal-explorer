import { assert } from "../assert";
import { createColorSettingRow, createSliderSettingRows } from "./ui.utils";

export class GeneralTabSettings {
  private opacity_ = 40;
  private bgColor_ = "#1e1e1e";
  private fgColor_ = "#ffffff";

  constructor() {
    const uiSettings = document.querySelector<HTMLDivElement>("#ui-settings");

    assert(uiSettings, "Required general settings elements not found in the DOM");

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
  }

  private applyColors_() {
    document.documentElement.style.setProperty("--color-bg-base", this.bgColor_);
    document.documentElement.style.setProperty("--color-fg", this.fgColor_);
  }

  private applyOpacity_() {
    document.documentElement.style.setProperty("--color-bg-opacity", `${this.opacity_.toString()}%`);
  }
}
