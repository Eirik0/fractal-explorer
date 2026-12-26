import { type AppStateStore } from "../core_protocol/app_state.ts";
import { assert } from "../core_protocol/assert.ts";
import { CLIENT_RESET_VIEW } from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { createShortcutsDialog } from "./hud/shortcuts_dialog_dom.ts";
import { HudSurfaceCoordinator } from "./hud/surface_coordinator.ts";
import { initializeKeyboardController } from "./input/keyboard_controller.ts";
import { initializePointerController } from "./input/pointer_controller.ts";
import { SHORTCUT_SECTIONS } from "./input/shortcut_registry.ts";
import { initializeSettingsController } from "./settings/controller.ts";
import { Viewport } from "./viewport.ts";

export interface MountExplorerUiOptions {
  readonly store: AppStateStore;
  readonly transport: RenderTransport;
  readonly viewportStage: HTMLElement;
  readonly maxPixels?: number | undefined;
  readonly threadsNotice?: string | undefined;
}

export function mountExplorerUi(options: MountExplorerUiOptions): () => void {
  const viewport = new Viewport(options.transport, options.maxPixels);
  // Register pointer marquee Escape handling before HudSurfaceCoordinator so cancelling an
  // active marquee prevents Escape from dismissing an open panel.
  const disposePointer = initializePointerController(
    options.transport,
    options.viewportStage,
    viewport,
  );
  const { surfaces, disposeHud } = mountHudSurfaces(options.transport);

  const disposeKeyboard = initializeKeyboardController(
    options.transport,
    options.viewportStage,
    viewport,
    {
      isModalOpen: () => surfaces.hasOpenModal(),
      onToggleShortcuts: () => {
        surfaces.toggleDialog("shortcuts");
      },
    },
  );
  const disposeSettings = initializeSettingsController(
    options.store,
    options.transport,
    viewport,
    options.threadsNotice ? { threadsNotice: options.threadsNotice } : undefined,
  );
  return (): void => {
    disposeSettings();
    disposeKeyboard();
    disposeHud();
    disposePointer();
    viewport.dispose();
  };
}

function mountHudSurfaces(transport: RenderTransport): {
  readonly surfaces: HudSurfaceCoordinator;
  readonly disposeHud: () => void;
} {
  const abort = new AbortController();
  const helpButton = document.querySelector<HTMLButtonElement>("#help-button");
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const resetViewButton = document.querySelector<HTMLButtonElement>("#reset-view-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");
  assert(
    helpButton && settingsButton && resetViewButton && settingsPane,
    "Required HUD elements not found in the DOM",
  );

  resetViewButton.addEventListener(
    "click",
    () => {
      transport.sendClientMessage({ type: CLIENT_RESET_VIEW });
    },
    { signal: abort.signal },
  );

  const surfaces = new HudSurfaceCoordinator();
  surfaces.registerPanel({
    id: "settings",
    button: settingsButton,
    panel: settingsPane,
  });
  const shortcutsDialog = createShortcutsDialog(SHORTCUT_SECTIONS, abort.signal);
  settingsPane.after(shortcutsDialog);
  surfaces.registerDialog({
    id: "shortcuts",
    dialog: shortcutsDialog,
    trigger: helpButton,
  });

  return {
    surfaces,
    disposeHud: (): void => {
      shortcutsDialog.remove();
      abort.abort();
      surfaces.dispose();
    },
  };
}
