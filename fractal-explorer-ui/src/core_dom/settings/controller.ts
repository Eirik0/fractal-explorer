import {
  type AppStateStore,
  type AppStateView,
  bindTransportSync,
} from "../../core_protocol/app_state.ts";
import { type AppStateSnapshot } from "../../core_protocol/app_state_api.ts";
import { assert } from "../../core_protocol/assert.ts";
import { type ExplorerCommands } from "../../core_protocol/explorer_commands.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { createStatusPill } from "../status_pill_dom.ts";
import { type Viewport } from "../viewport.ts";
import { mountColorSettings } from "./color.ts";
import { mountFractalSettings } from "./fractal.ts";
import { mountGeneralSettings } from "./general.ts";
import { mountOverlaySettings } from "./overlay.ts";
import { mountRenderSettings } from "./render.ts";

export interface SettingsControllerOptions {
  readonly commands: ExplorerCommands;
  readonly threadsNotice?: string | undefined;
}

export function initializeSettingsController(
  store: AppStateStore,
  transport: RenderTransport,
  viewport: Viewport,
  options: SettingsControllerOptions,
): () => void {
  const abort = new AbortController();
  const { signal } = abort;
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");

  assert(settingsPane, "Required settings elements not found in the DOM");

  initializeTabs(settingsPane, signal);

  const threadsNotice = options.threadsNotice;
  const views: readonly AppStateView[] = [
    mountGeneralSettings(store, viewport, signal),
    mountFractalSettings(store, options.commands, signal),
    mountRenderSettings(store, signal, threadsNotice),
    mountOverlaySettings(store, signal),
    mountColorSettings(store, signal),
  ];

  const statusPill = threadsNotice ? createStatusPill(threadsNotice, signal) : undefined;
  if (statusPill) {
    settingsPane.before(statusPill);
  }

  const syncAll = (state: AppStateSnapshot): void => {
    for (const view of views) {
      view.sync(state);
    }
  };

  const unbindTransport = bindTransportSync(store, transport);
  watchReducedMotion(store, signal);
  const unsubscribe = store.subscribe(syncAll);
  syncAll(store.getSnapshot());

  return (): void => {
    statusPill?.remove();
    unsubscribe();
    unbindTransport();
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

function watchReducedMotion(store: AppStateStore, signal: AbortSignal): void {
  const mediaQuery = globalThis.matchMedia("(prefers-reduced-motion: reduce)");
  store.applyReducedMotion(mediaQuery.matches);
  mediaQuery.addEventListener(
    "change",
    event => {
      store.applyReducedMotion(event.matches);
    },
    { signal },
  );
}
