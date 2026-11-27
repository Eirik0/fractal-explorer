import { type ServerInit } from "../api";
import { assert } from "../assert";
import { ColorTabSettings } from "./color.tab";
import { FractalTabSettings } from "./fractal.tab";
import { GeneralTabSettings } from "./general.tab";
import { initializeTabs } from "./ui.utils";

const preventPropagation = (event: Event) => {
  event.stopPropagation();
};

export function initializeSettingsController(worker: Worker, init: ServerInit): void {
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");

  assert(settingsButton && settingsPane, "Required settings elements not found in the DOM");

  settingsButton.addEventListener("click", () => {
    settingsPane.classList.toggle("hidden");
  });
  settingsButton.addEventListener("mousedown", preventPropagation);
  settingsPane.addEventListener("mousedown", preventPropagation);
  settingsPane.addEventListener("wheel", preventPropagation, { passive: false });

  initializeTabs(settingsPane);

  new GeneralTabSettings(worker, init.threads, init.renderIndicator);
  new FractalTabSettings(worker, init.fractal, init.maxIterations);
  new ColorTabSettings(worker, init.palette);
}
