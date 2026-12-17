import { type AppStateStore, type AppStateView } from "../../core_protocol/app_state.ts";
import { type AppStateSnapshot } from "../../core_protocol/app_state_api.ts";
import { assert } from "../../core_protocol/assert.ts";
import { createCheckboxSettingRow } from "./controls_dom.ts";

export function mountOverlaySettings(store: AppStateStore, signal: AbortSignal): AppStateView {
  const overlaySettings = document.querySelector<HTMLFieldSetElement>("#overlay-settings");
  assert(overlaySettings, "Required overlay settings element not found in the DOM");

  const initial = store.getSnapshot().indicators;
  const renderControl = createCheckboxSettingRow(
    "Render Indicator:",
    initial.renderIndicator,
    renderIndicator => {
      store.setIndicators({ renderIndicator });
    },
    signal,
  );

  const splitControl = createCheckboxSettingRow(
    "Split Indicator:",
    initial.splitIndicator,
    splitIndicator => {
      store.setIndicators({ splitIndicator });
    },
    signal,
  );

  const completionControl = createCheckboxSettingRow(
    "Completion Indicator:",
    initial.completionIndicator,
    completionIndicator => {
      store.setIndicators({ completionIndicator });
    },
    signal,
  );

  overlaySettings.append(renderControl.element, splitControl.element, completionControl.element);

  return {
    sync: (state: AppStateSnapshot): void => {
      renderControl.sync(state.indicators.renderIndicator);
      splitControl.sync(state.indicators.splitIndicator);
      completionControl.sync(state.indicators.completionIndicator);
    },
  };
}
