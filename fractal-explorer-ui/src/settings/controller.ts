import { type ServerInit } from "../api";
import { assert } from "../assert";
import { type Viewport } from "../viewport";
import { ColorTabSettings } from "./color.tab";
import { FractalTabSettings } from "./fractal.tab";
import { GeneralTabSettings } from "./general.tab";
import { initializeTabs } from "./ui.utils";

export function initializeSettingsController(worker: Worker, viewport: Viewport, init: ServerInit): void {
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");

  assert(settingsButton && settingsPane, "Required settings elements not found in the DOM");

  settingsButton.addEventListener("click", () => {
    settingsPane.classList.toggle("hidden");
  });

  initializeTabs(settingsPane);

  new GeneralTabSettings(worker, viewport, init.threads, init.renderIndicator);
  new FractalTabSettings(worker, init.fractal, init.maxIterations);
  new ColorTabSettings(worker, init.palette);
}
