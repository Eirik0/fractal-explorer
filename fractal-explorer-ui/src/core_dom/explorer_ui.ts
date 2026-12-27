import { type AppStateStore } from "../core_protocol/app_state.ts";
import { assert } from "../core_protocol/assert.ts";
import { ExplorerCommands } from "../core_protocol/explorer_commands.ts";
import { type PresetDescriptor } from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { createPresetGalleryDom } from "./hud/preset_gallery_dom.ts";
import { createShortcutsDialog } from "./hud/shortcuts_dialog_dom.ts";
import { HudSurfaceCoordinator } from "./hud/surface_coordinator.ts";
import { initializeKeyboardController } from "./input/keyboard_controller.ts";
import { initializePointerController } from "./input/pointer_controller.ts";
import { SHORTCUT_SECTIONS } from "./input/shortcut_registry.ts";
import { initializeSettingsController } from "./settings/controller.ts";
import { initializeSettingsTabs } from "./settings/tabs_dom.ts";
import { Viewport } from "./viewport.ts";

export interface MountExplorerUiOptions {
  readonly store: AppStateStore;
  readonly transport: RenderTransport;
  readonly viewportStage: HTMLElement;
  readonly presets: readonly PresetDescriptor[];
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
  const commands = new ExplorerCommands(options.store, options.transport);
  const { surfaces, disposeHud } = mountHudSurfaces(commands, options.presets);

  const disposeKeyboard = initializeKeyboardController(
    options.transport,
    options.viewportStage,
    viewport,
    {
      isModalOpen: () => surfaces.hasOpenModal(),
      onResetView: () => {
        commands.resetView();
      },
      onTogglePresets: () => {
        surfaces.togglePanel("presets");
      },
      onToggleShortcuts: () => {
        surfaces.toggleDialog("shortcuts");
      },
    },
  );
  const disposeSettings = initializeSettingsController(options.store, options.transport, viewport, {
    commands,
    ...(options.threadsNotice ? { threadsNotice: options.threadsNotice } : {}),
  });
  return (): void => {
    disposeSettings();
    disposeKeyboard();
    disposeHud();
    disposePointer();
    viewport.dispose();
  };
}

function mountHudSurfaces(
  commands: ExplorerCommands,
  presets: readonly PresetDescriptor[],
): {
  readonly surfaces: HudSurfaceCoordinator;
  readonly disposeHud: () => void;
} {
  const abort = new AbortController();
  const { helpButton, settingsButton, presetsButton, resetViewButton, settingsPane } =
    queryRequiredHudElements();

  resetViewButton.addEventListener(
    "click",
    () => {
      commands.resetView();
    },
    { signal: abort.signal },
  );

  const settingsTabs = initializeSettingsTabs(settingsPane, abort.signal);
  const surfaces = new HudSurfaceCoordinator();
  surfaces.registerPanel({
    id: "settings",
    button: settingsButton,
    panel: settingsPane,
    onBeforeClose: settingsTabs.saveActiveScroll,
    onAfterOpen: settingsTabs.restoreActiveScroll,
  });

  const presetsGallery = createPresetGalleryDom({
    presets,
    onSelectPreset: preset => {
      commands.applyPreset(preset);
    },
    onClose: () => {
      surfaces.closeActivePanel(true);
    },
    signal: abort.signal,
  });
  const shortcutsDialog = createShortcutsDialog(SHORTCUT_SECTIONS, abort.signal);
  settingsPane.after(presetsGallery.panel, shortcutsDialog);
  surfaces.registerPanel({
    id: "presets",
    button: presetsButton,
    panel: presetsGallery.panel,
    onBeforeClose: presetsGallery.saveScroll,
    onAfterOpen: presetsGallery.restoreScroll,
  });
  surfaces.registerDialog({
    id: "shortcuts",
    dialog: shortcutsDialog,
    trigger: helpButton,
  });

  return {
    surfaces,
    disposeHud: (): void => {
      presetsGallery.panel.remove();
      shortcutsDialog.remove();
      abort.abort();
      surfaces.dispose();
    },
  };
}

function queryRequiredHudElements(): {
  readonly helpButton: HTMLButtonElement;
  readonly settingsButton: HTMLButtonElement;
  readonly presetsButton: HTMLButtonElement;
  readonly resetViewButton: HTMLButtonElement;
  readonly settingsPane: HTMLDivElement;
} {
  const helpButton = document.querySelector<HTMLButtonElement>("#help-button");
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const presetsButton = document.querySelector<HTMLButtonElement>("#presets-button");
  const resetViewButton = document.querySelector<HTMLButtonElement>("#reset-view-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");
  assert(
    helpButton && settingsButton && presetsButton && resetViewButton && settingsPane,
    "Required HUD elements not found in the DOM",
  );
  return { helpButton, settingsButton, presetsButton, resetViewButton, settingsPane };
}
