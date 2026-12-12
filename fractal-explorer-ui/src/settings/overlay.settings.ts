import { type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Message from "../message.types.ts";
import { createCheckboxSettingRow } from "./ui.utils.ts";

export function mountOverlaySettings(worker: Worker): void {
  const overlaySettings = document.querySelector<HTMLFieldSetElement>("#overlay-settings");
  assert(overlaySettings, "Required overlay settings element not found in the DOM");

  let renderIndicator = true;
  let splitIndicator = true;
  let completionIndicator = true;

  const sendIndicatorSettings = (): void => {
    const message: WorkerMessage = {
      type: Message.INDICATOR_SETTINGS,
      renderIndicator,
      splitIndicator,
      completionIndicator,
    };
    worker.postMessage(message);
  };

  const renderIndicatorRow = createCheckboxSettingRow(
    "Render Indicator:",
    renderIndicator,
    checked => {
      renderIndicator = checked;
      sendIndicatorSettings();
    },
  );

  const splitIndicatorRow = createCheckboxSettingRow(
    "Split Indicator:",
    splitIndicator,
    checked => {
      splitIndicator = checked;
      sendIndicatorSettings();
    },
  );

  const completionIndicatorRow = createCheckboxSettingRow(
    "Completion Indicator:",
    completionIndicator,
    checked => {
      completionIndicator = checked;
      sendIndicatorSettings();
    },
  );

  overlaySettings.append(renderIndicatorRow, splitIndicatorRow, completionIndicatorRow);
}
