import { type ServerInit } from "../api.ts";
import { assert } from "../assert.ts";
import { type Viewport } from "../viewport.ts";
import { ColorSettings } from "./color.settings.ts";
import { FractalSettings } from "./fractal.settings.ts";
import { GeneralSettings } from "./general.settings.ts";
import { RenderSettings } from "./render.settings.ts";
import { initializeTabs } from "./ui.utils.ts";

export function initializeSettingsController(worker: Worker, viewport: Viewport, init: ServerInit): void {
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");

  assert(settingsButton && settingsPane, "Required settings elements not found in the DOM");

  settingsButton.addEventListener("click", () => {
    settingsPane.classList.toggle("hidden");
  });

  initializeTabs(settingsPane);

  new GeneralSettings(worker, viewport);
  new FractalSettings(worker, init.fractal);
  new RenderSettings(worker, init.maxIterations, init.strategy, init.threads);
  new ColorSettings(worker, init.palette);
}
