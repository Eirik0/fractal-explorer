import { assert } from "../../core_protocol/assert.ts";
import { CLIENT_RESET_VIEW, type ServerInit } from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { type Viewport } from "../viewport.ts";
import { mountColorSettings } from "./color.ts";
import { mountFractalSettings } from "./fractal.ts";
import { mountGeneralSettings } from "./general.ts";
import { mountOverlaySettings } from "./overlay.ts";
import { mountRenderSettings } from "./render.ts";

export function initializeSettingsController(
  transport: RenderTransport,
  viewport: Viewport,
  init: ServerInit,
): () => void {
  const abort = new AbortController();
  const { signal } = abort;
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const resetViewButton = document.querySelector<HTMLButtonElement>("#reset-view-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");

  assert(
    settingsButton && resetViewButton && settingsPane,
    "Required settings elements not found in the DOM",
  );

  settingsButton.addEventListener(
    "click",
    () => {
      settingsPane.classList.toggle("hidden");
    },
    { signal },
  );

  resetViewButton.addEventListener(
    "click",
    () => {
      transport.sendClientMessage({ type: CLIENT_RESET_VIEW });
    },
    { signal },
  );

  initializeTabs(settingsPane, signal);

  mountGeneralSettings(viewport);
  mountFractalSettings(transport, init.fractal);
  mountRenderSettings(transport, init);
  mountOverlaySettings(transport);
  mountColorSettings(transport, init.palette);

  return (): void => {
    abort.abort();
  };
}

function initializeTabs(container: HTMLElement, signal: AbortSignal): void {
  const tabButtons = container.querySelectorAll<HTMLButtonElement>(".tab-button");
  const tabs: [HTMLButtonElement, HTMLElement][] = [...tabButtons].map(button => {
    const tabSelector = button.dataset["tabTarget"];
    assert(tabSelector, "Tab button must have a data-tab-target attribute");
    const tabContent = container.querySelector<HTMLElement>(tabSelector);
    assert(tabContent, `Content for tab ${tabSelector} not found`);
    return [button, tabContent];
  });

  for (const [selectedButton] of tabs) {
    selectedButton.addEventListener(
      "click",
      () => {
        for (const [button, content] of tabs) {
          const active = button === selectedButton;
          button.classList.toggle("active", active);
          content.classList.toggle("hidden", !active);
        }
      },
      { signal },
    );
  }
}
