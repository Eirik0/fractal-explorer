import { type ServerInit, type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Message from "../message.types.ts";
import { type Viewport } from "../viewport.ts";
import { mountColorSettings } from "./color.settings.ts";
import { mountFractalSettings } from "./fractal.settings.ts";
import { mountGeneralSettings } from "./general.settings.ts";
import { mountRenderSettings } from "./render.settings.ts";
import { initializeTabs } from "./ui.utils.ts";

export function initializeSettingsController(worker: Worker, viewport: Viewport, init: ServerInit): void {
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const resetViewButton = document.querySelector<HTMLButtonElement>("#reset-view-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");

  assert(settingsButton && resetViewButton && settingsPane, "Required settings elements not found in the DOM");

  settingsButton.addEventListener("click", () => {
    settingsPane.classList.toggle("hidden");
  });

  resetViewButton.addEventListener("click", () => {
    const message: WorkerMessage = { type: Message.RESET_VIEW };
    worker.postMessage(message);
  });

  initializeTabs(settingsPane);

  mountGeneralSettings(worker, viewport);
  mountFractalSettings(worker, init.fractal);
  mountRenderSettings(worker, init.maxIterations, init.strategy, init.threads);
  mountColorSettings(worker, init.palette);
}
