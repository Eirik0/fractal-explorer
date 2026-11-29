import { type ServerInit } from "../api.ts";
import { assert } from "../assert.ts";
import { type Viewport } from "../viewport.ts";
import { ColorTabSettings } from "./color.tab.ts";
import { FractalTabSettings } from "./fractal.tab.ts";
import { GeneralTabSettings } from "./general.tab.ts";
import { initializeTabs } from "./ui.utils.ts";

export function initializeSettingsController(worker: Worker, viewport: Viewport, init: ServerInit): void {
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");

  assert(settingsButton && settingsPane, "Required settings elements not found in the DOM");

  settingsButton.addEventListener("click", () => {
    settingsPane.classList.toggle("hidden");
  });

  initializeTabs(settingsPane);

  new GeneralTabSettings(worker, viewport, init.threads);
  new FractalTabSettings(worker, init.fractal, init.maxIterations, init.strategy);
  new ColorTabSettings(worker, init.palette);
}
