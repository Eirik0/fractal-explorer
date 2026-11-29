import { type ServerInit } from "../api.ts";
import { assert } from "../assert.ts";
import { type Viewport } from "../viewport.ts";
import { mountColorSettings } from "./color.settings.ts";
import { mountFractalSettings } from "./fractal.settings.ts";
import { mountGeneralSettings } from "./general.settings.ts";
import { mountRenderSettings } from "./render.settings.ts";
import { initializeTabs } from "./ui.utils.ts";

export function initializeSettingsController(worker: Worker, viewport: Viewport, init: ServerInit): void {
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");

  assert(settingsButton && settingsPane, "Required settings elements not found in the DOM");

  settingsButton.addEventListener("click", () => {
    settingsPane.classList.toggle("hidden");
  });

  initializeTabs(settingsPane);

  mountGeneralSettings(worker, viewport);
  mountFractalSettings(worker, init.fractal);
  mountRenderSettings(worker, init.maxIterations, init.strategy, init.threads);
  mountColorSettings(worker, init.palette);
}
