import { type ServerInit, type WorkerMessage } from "../api.ts";
import { assert } from "../assert.ts";
import * as Message from "../message.types.ts";
import { type Viewport } from "../viewport.ts";
import { mountColorSettings } from "./color.settings.ts";
import { mountFractalSettings } from "./fractal.settings.ts";
import { mountGeneralSettings } from "./general.settings.ts";
import { mountOverlaySettings } from "./overlay.settings.ts";
import { mountRenderSettings } from "./render.settings.ts";

function initializeTabs(container: HTMLElement): void {
  const tabButtons = container.querySelectorAll<HTMLButtonElement>(".tab-button");
  const tabs: [HTMLButtonElement, HTMLElement][] = [...tabButtons].map(button => {
    const tabSelector = button.dataset["tabTarget"];
    assert(tabSelector, "Tab button must have a data-tab-target attribute");
    const tabContent = container.querySelector<HTMLElement>(tabSelector);
    assert(tabContent, `Content for tab ${tabSelector} not found`);
    return [button, tabContent];
  });

  for (const [selectedButton] of tabs) {
    selectedButton.addEventListener("click", () => {
      for (const [button, content] of tabs) {
        const active = button === selectedButton;
        button.classList.toggle("active", active);
        content.classList.toggle("hidden", !active);
      }
    });
  }
}

export function initializeSettingsController(
  worker: Worker,
  viewport: Viewport,
  init: ServerInit,
): void {
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const resetViewButton = document.querySelector<HTMLButtonElement>("#reset-view-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");

  assert(
    settingsButton && resetViewButton && settingsPane,
    "Required settings elements not found in the DOM",
  );

  settingsButton.addEventListener("click", () => {
    settingsPane.classList.toggle("hidden");
  });

  resetViewButton.addEventListener("click", () => {
    const message: WorkerMessage = { type: Message.RESET_VIEW };
    worker.postMessage(message);
  });

  initializeTabs(settingsPane);

  mountGeneralSettings(viewport);
  mountFractalSettings(worker, init.fractal);
  mountRenderSettings(worker, init);
  mountOverlaySettings(worker);
  mountColorSettings(worker, init.palette);
}
