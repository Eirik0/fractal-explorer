import { type ColorStep, type WorkerMessage } from "../api";
import { assert } from "../assert";
import * as Message from "../message.types";
import { createButton, createColorSettingRow, createGroup, createSliderSettingRows, hexToRgb } from "./ui.utils";

const DEFAULT_STEPS = 256;
const INITIAL_START_COLOR = "#000000";
const INITIAL_END_COLOR = "#ffffff";
const DEFAULT_ADDED_COLOR = "#ff0000";

class ColorStop {
  public readonly element_: HTMLDivElement;

  constructor(
    private color_: string,
    private steps_: number,
    onUpdate: () => void,
    onRemove: (stop: ColorStop) => void,
  ) {
    const colorRow = createColorSettingRow("Color:", this.color_, value => {
      this.color_ = value;
      onUpdate();
    });

    const stepRows = createSliderSettingRows("Steps:", "1", "1000", "1", this.steps_, Number.parseInt, parsed => {
      if (parsed < 1) return;
      this.steps_ = parsed;
      onUpdate();
    });

    const removeButton = createButton("Remove", () => {
      onRemove(this);
    });

    this.element_ = createGroup(colorRow, ...stepRows, removeButton);
  }

  public toColorStep_(): ColorStep {
    const [r, g, b] = hexToRgb(this.color_);
    return { r, g, b, steps: this.steps_ };
  }
}

export class ColorTabSettings {
  private readonly colorList_: HTMLDivElement;
  private readonly stops_: ColorStop[] = [];

  constructor(private readonly worker_: Worker) {
    const colorList = document.querySelector<HTMLDivElement>("#color-list");
    const colorControls = document.querySelector<HTMLDivElement>("#color-controls");

    assert(colorList && colorControls, "Required color settings elements not found in the DOM");

    this.colorList_ = colorList;

    const addButton = createButton("Add Color", () => {
      this.addStop_(DEFAULT_ADDED_COLOR, DEFAULT_STEPS);
      this.sendColorSettings_();
    });
    colorControls.append(addButton);

    this.addStop_(INITIAL_START_COLOR, DEFAULT_STEPS);
    this.addStop_(INITIAL_END_COLOR, DEFAULT_STEPS);
    this.sendColorSettings_();
  }

  private addStop_(color: string, steps: number) {
    const stop = new ColorStop(
      color,
      steps,
      () => {
        this.sendColorSettings_();
      },
      removed => {
        this.removeStop_(removed);
      },
    );
    this.stops_.push(stop);
    this.colorList_.append(stop.element_);
  }

  private removeStop_(stop: ColorStop) {
    const index = this.stops_.indexOf(stop);
    if (index === -1) return;
    this.stops_.splice(index, 1);
    stop.element_.remove();
    this.sendColorSettings_();
  }

  private sendColorSettings_() {
    const message: WorkerMessage = {
      type: Message.COLOR_SETTINGS,
      palette: this.stops_.map(stop => stop.toColorStep_()),
    };

    this.worker_.postMessage(message);
  }
}
