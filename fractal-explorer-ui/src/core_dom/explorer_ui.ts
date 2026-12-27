import { type AppStateStore } from "../core_protocol/app_state.ts";
import { assert } from "../core_protocol/assert.ts";
import { ExplorerCommands } from "../core_protocol/explorer_commands.ts";
import { type PresetDescriptor } from "../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { createDiagnosticsPanelDom } from "./hud/diagnostics_panel_dom.ts";
import { createPresetGalleryDom } from "./hud/preset_gallery_dom.ts";
import { type FormattedRenderStatus } from "./hud/render_status_format.ts";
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
  readonly showToast: (text: string) => void;
  readonly presets: readonly PresetDescriptor[];
  readonly maxPixels?: number | undefined;
  readonly threadsNotice?: string | undefined;
}

export interface ExplorerUiHandle {
  readonly setRenderStatus: (status: FormattedRenderStatus) => void;
  readonly dispose: () => void;
}

export function mountExplorerUi(options: MountExplorerUiOptions): ExplorerUiHandle {
  const viewport = new Viewport(options.transport, options.maxPixels);
  // Register pointer marquee Escape handling before HudSurfaceCoordinator so cancelling an
  // active marquee prevents Escape from dismissing an open panel.
  const disposePointer = initializePointerController(
    options.transport,
    options.viewportStage,
    viewport,
  );
  const commands = new ExplorerCommands(options.store, options.transport);

  const resetViewWithToast = (): void => {
    commands.resetView();
    options.showToast("View reset");
  };

  const { surfaces, setRenderStatus, disposeHud } = mountHudSurfaces({
    commands,
    presets: options.presets,
    showToast: options.showToast,
    onResetView: resetViewWithToast,
  });

  const disposeKeyboard = initializeKeyboardController(
    options.transport,
    options.viewportStage,
    viewport,
    {
      isModalOpen: () => surfaces.hasOpenModal(),
      onResetView: resetViewWithToast,
      onTogglePresets: () => {
        surfaces.togglePanel("presets");
      },
      onToggleDiagnostics: () => {
        surfaces.togglePanel("diagnostics");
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
  return {
    setRenderStatus,
    dispose: (): void => {
      disposeSettings();
      disposeKeyboard();
      disposeHud();
      disposePointer();
      viewport.dispose();
    },
  };
}

interface HudSurfaceOptions {
  readonly commands: ExplorerCommands;
  readonly presets: readonly PresetDescriptor[];
  readonly showToast: (text: string) => void;
  readonly onResetView: () => void;
}

interface HudSurfaceMount {
  readonly surfaces: HudSurfaceCoordinator;
  readonly setRenderStatus: (status: FormattedRenderStatus) => void;
  readonly disposeHud: () => void;
}

interface RequiredHudElements {
  readonly helpButton: HTMLButtonElement;
  readonly settingsButton: HTMLButtonElement;
  readonly presetsButton: HTMLButtonElement;
  readonly diagnosticsButton: HTMLButtonElement;
  readonly resetViewButton: HTMLButtonElement;
  readonly settingsPane: HTMLDivElement;
}

function mountHudSurfaces(options: HudSurfaceOptions): HudSurfaceMount {
  const abort = new AbortController();
  const elements = queryRequiredHudElements();
  elements.resetViewButton.addEventListener("click", options.onResetView, { signal: abort.signal });

  const presetsGallery = createPresetGalleryDom({
    presets: options.presets,
    onSelectPreset: preset => {
      options.commands.applyPreset(preset);
      options.showToast(`Preset: ${preset.name}`);
    },
    signal: abort.signal,
  });
  const diagnosticsPanel = createDiagnosticsPanelDom();
  const shortcutsDialog = createShortcutsDialog(SHORTCUT_SECTIONS, abort.signal);
  elements.settingsPane.after(presetsGallery.panel, diagnosticsPanel.panel, shortcutsDialog);

  const surfaces = registerHudSurfaces({
    elements,
    presetsGallery,
    diagnosticsPanel,
    shortcutsDialog,
    signal: abort.signal,
  });

  return {
    surfaces,
    setRenderStatus: (status: FormattedRenderStatus): void => {
      diagnosticsPanel.setRenderStatus(status);
    },
    disposeHud: (): void => {
      presetsGallery.panel.remove();
      diagnosticsPanel.panel.remove();
      shortcutsDialog.remove();
      abort.abort();
      surfaces.dispose();
    },
  };
}

function registerHudSurfaces(options: {
  readonly elements: RequiredHudElements;
  readonly presetsGallery: ReturnType<typeof createPresetGalleryDom>;
  readonly diagnosticsPanel: ReturnType<typeof createDiagnosticsPanelDom>;
  readonly shortcutsDialog: HTMLDialogElement;
  readonly signal: AbortSignal;
}): HudSurfaceCoordinator {
  const settingsTabs = initializeSettingsTabs(options.elements.settingsPane, options.signal);
  const surfaces = new HudSurfaceCoordinator();
  surfaces.registerPanel({
    id: "settings",
    button: options.elements.settingsButton,
    panel: options.elements.settingsPane,
    onBeforeClose: settingsTabs.saveActiveScroll,
    onAfterOpen: settingsTabs.restoreActiveScroll,
  });
  surfaces.registerPanel({
    id: "presets",
    button: options.elements.presetsButton,
    panel: options.presetsGallery.panel,
    onBeforeClose: options.presetsGallery.saveScroll,
    onAfterOpen: options.presetsGallery.restoreScroll,
  });
  surfaces.registerPanel({
    id: "diagnostics",
    button: options.elements.diagnosticsButton,
    panel: options.diagnosticsPanel.panel,
    onBeforeClose: options.diagnosticsPanel.onBeforeClose,
    onAfterOpen: options.diagnosticsPanel.onAfterOpen,
  });
  surfaces.registerDialog({
    id: "shortcuts",
    dialog: options.shortcutsDialog,
    trigger: options.elements.helpButton,
  });
  return surfaces;
}

function queryRequiredHudElements(): RequiredHudElements {
  const helpButton = document.querySelector<HTMLButtonElement>("#help-button");
  const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button");
  const presetsButton = document.querySelector<HTMLButtonElement>("#presets-button");
  const diagnosticsButton = document.querySelector<HTMLButtonElement>("#diagnostics-button");
  const resetViewButton = document.querySelector<HTMLButtonElement>("#reset-view-button");
  const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");
  assert(
    helpButton
      && settingsButton
      && presetsButton
      && diagnosticsButton
      && resetViewButton
      && settingsPane,
    "Required HUD elements not found in the DOM",
  );
  return {
    helpButton,
    settingsButton,
    presetsButton,
    diagnosticsButton,
    resetViewButton,
    settingsPane,
  };
}
