import {
  CLIENT_RESET_VIEW,
  CLIENT_TRANSFORM_VIEW,
  type ClientMessage,
} from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { type Viewport } from "../viewport.ts";
import {
  CANVAS_NAVIGATION_ACTIONS,
  DIAGNOSTICS_TOGGLE_KEY_LOWER,
  DIAGNOSTICS_TOGGLE_KEY_UPPER,
  KEYBOARD_PAN_FRACTION,
  PRESETS_TOGGLE_KEY_LOWER,
  PRESETS_TOGGLE_KEY_UPPER,
  RESET_VIEW_HOME_KEY,
  RESET_VIEW_KEY_LOWER,
  RESET_VIEW_KEY_UPPER,
  SHORTCUT_TOGGLE_KEY,
} from "./shortcut_registry.ts";

export interface ShortcutEventInfo {
  readonly key: string;
  readonly hasModifier: boolean;
  readonly repeat: boolean;
  readonly targetTagName: string | undefined;
  readonly isContentEditable?: boolean | undefined;
  readonly isInsidePanel?: boolean | undefined;
  readonly isModalOpen?: boolean | undefined;
}

export interface KeyboardStageMetrics {
  readonly width: number;
  readonly height: number;
  readonly scale: number;
}

export interface KeyboardControllerOptions {
  readonly isModalOpen?: (() => boolean) | undefined;
  readonly onResetView?: (() => void) | undefined;
  readonly onTogglePresets?: (() => void) | undefined;
  readonly onToggleDiagnostics?: (() => void) | undefined;
  readonly onToggleShortcuts?: (() => void) | undefined;
}

export function initializeKeyboardController(
  transport: RenderTransport,
  stage: HTMLElement,
  viewport: Viewport,
  options?: KeyboardControllerOptions,
): () => void {
  const abort = new AbortController();

  const readStage = (): KeyboardStageMetrics => {
    const rect = stage.getBoundingClientRect();
    return {
      width: rect.width,
      height: rect.height,
      scale: viewport.getScale(),
    };
  };

  const isModalOpen = options?.isModalOpen;
  const onResetView = options?.onResetView;

  globalThis.addEventListener(
    "keydown",
    (event: KeyboardEvent) => {
      const info = extractShortcutEventInfo(event, isModalOpen?.() ?? false);
      if (handleUiToggleShortcut(event, info, options)) {
        return;
      }
      const command = resolveKeyboardCommand(info, readStage);
      if (!command) {
        return;
      }
      event.preventDefault();
      dispatchKeyboardCommand(command, transport, onResetView);
    },
    { signal: abort.signal },
  );
  return (): void => {
    abort.abort();
  };
}

export function isShortcutsToggleEvent(info: ShortcutEventInfo): boolean {
  return (
    info.key === SHORTCUT_TOGGLE_KEY && !info.hasModifier && !info.repeat && !isEditableTarget(info)
  );
}

export function isPresetsToggleEvent(info: ShortcutEventInfo): boolean {
  return (
    (info.key === PRESETS_TOGGLE_KEY_LOWER || info.key === PRESETS_TOGGLE_KEY_UPPER)
    && !info.hasModifier
    && !info.repeat
    && !info.isModalOpen
    && !isEditableTarget(info)
  );
}

export function isDiagnosticsToggleEvent(info: ShortcutEventInfo): boolean {
  return (
    (info.key === DIAGNOSTICS_TOGGLE_KEY_LOWER || info.key === DIAGNOSTICS_TOGGLE_KEY_UPPER)
    && !info.hasModifier
    && !info.repeat
    && !info.isModalOpen
    && !isEditableTarget(info)
  );
}

export function resolveKeyboardCommand(
  info: ShortcutEventInfo,
  readStage: () => KeyboardStageMetrics,
): ClientMessage | undefined {
  if (info.hasModifier || info.isModalOpen || isEditableTarget(info)) {
    return undefined;
  }
  if (info.key === RESET_VIEW_KEY_LOWER || info.key === RESET_VIEW_KEY_UPPER) {
    return info.repeat ? undefined : { type: CLIENT_RESET_VIEW };
  }
  if (isCanvasNavigationBlocked(info)) {
    return undefined;
  }
  if (info.key === RESET_VIEW_HOME_KEY) {
    return info.repeat ? undefined : { type: CLIENT_RESET_VIEW };
  }
  return resolveNavigationTransform(info.key, readStage);
}

function handleUiToggleShortcut(
  event: KeyboardEvent,
  info: ShortcutEventInfo,
  options: KeyboardControllerOptions | undefined,
): boolean {
  if (isShortcutsToggleEvent(info)) {
    if (options?.onToggleShortcuts) {
      event.preventDefault();
      options.onToggleShortcuts();
    }
    return true;
  }
  if (isPresetsToggleEvent(info)) {
    if (options?.onTogglePresets) {
      event.preventDefault();
      options.onTogglePresets();
    }
    return true;
  }
  if (isDiagnosticsToggleEvent(info)) {
    if (options?.onToggleDiagnostics) {
      event.preventDefault();
      options.onToggleDiagnostics();
    }
    return true;
  }
  return false;
}

function dispatchKeyboardCommand(
  command: ClientMessage,
  transport: RenderTransport,
  onResetView: (() => void) | undefined,
): void {
  if (command.type === CLIENT_RESET_VIEW && onResetView) {
    onResetView();
    return;
  }
  transport.sendClientMessage(command);
}

function extractShortcutEventInfo(event: KeyboardEvent, isModalOpen: boolean): ShortcutEventInfo {
  const target = event.target instanceof Element ? event.target : undefined;
  const isContentEditable = event.target instanceof HTMLElement && event.target.isContentEditable;
  const isInsidePanel = Boolean(target?.closest(".ui-panel, dialog"));
  return {
    key: event.key,
    hasModifier: event.ctrlKey || event.metaKey || event.altKey,
    repeat: event.repeat,
    targetTagName: target?.tagName,
    isContentEditable,
    isInsidePanel,
    isModalOpen,
  };
}

function isEditableTarget(info: ShortcutEventInfo): boolean {
  if (info.isContentEditable) {
    return true;
  }
  const tag = info.targetTagName;
  return tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA";
}

function isCanvasNavigationBlocked(info: ShortcutEventInfo): boolean {
  const tag = info.targetTagName;
  return Boolean(info.isInsidePanel) || tag === "BUTTON" || tag === "A";
}

function resolveNavigationTransform(
  key: string,
  readStage: () => KeyboardStageMetrics,
): ClientMessage | undefined {
  const action = CANVAS_NAVIGATION_ACTIONS.get(key);
  if (!action) {
    return undefined;
  }
  const stage = readStage();
  if (stage.width <= 0 || stage.height <= 0 || stage.scale <= 0) {
    return undefined;
  }
  if (action.kind === "pan") {
    const panStep = Math.max(
      1,
      Math.round(Math.min(stage.width, stage.height) * KEYBOARD_PAN_FRACTION * stage.scale),
    );
    return {
      type: CLIENT_TRANSFORM_VIEW,
      pan: { dx: action.panX * panStep, dy: action.panY * panStep },
    };
  }
  const anchorX = stage.width * 0.5 * stage.scale;
  const anchorY = stage.height * 0.5 * stage.scale;
  if (action.kind === "zoom") {
    return {
      type: CLIENT_TRANSFORM_VIEW,
      anchored: { anchorX, anchorY, logScale: action.logScale },
    };
  }
  return {
    type: CLIENT_TRANSFORM_VIEW,
    anchored: { anchorX, anchorY, deltaRotation: action.deltaRotation },
  };
}
