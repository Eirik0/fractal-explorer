import { assert } from "../../core_protocol/assert.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { createCheckboxSettingRow } from "./controls_dom.ts";

export function mountOverlaySettings(transport: RenderTransport): void {
  const overlaySettings = document.querySelector<HTMLFieldSetElement>("#overlay-settings");
  assert(overlaySettings, "Required overlay settings element not found in the DOM");

  let renderIndicator = true;
  let splitIndicator = true;
  let completionIndicator = true;

  const sendIndicatorSettings = (): void => {
    transport.sendIndicatorSettings({
      renderIndicator,
      splitIndicator,
      completionIndicator,
    });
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
