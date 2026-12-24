import {
  CLIENT_RESET_VIEW,
  CLIENT_TRANSFORM_VIEW,
  type ClientMessage,
} from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { type Viewport } from "../viewport.ts";

const KEYBOARD_PAN_FRACTION = 0.1;
const KEYBOARD_ZOOM_STEP = Math.LN2 * 0.5;
const KEYBOARD_ROTATION_STEP = Math.PI / 12;

type NavigationAction =
  | { readonly kind: "pan"; readonly panX: number; readonly panY: number }
  | { readonly kind: "zoom"; readonly logScale: number }
  | { readonly kind: "rotate"; readonly deltaRotation: number };

const NAVIGATION_ACTIONS: ReadonlyMap<string, NavigationAction> = new Map<string, NavigationAction>(
  [
    ["ArrowLeft", { kind: "pan", panX: 1, panY: 0 }],
    ["ArrowRight", { kind: "pan", panX: -1, panY: 0 }],
    ["ArrowUp", { kind: "pan", panX: 0, panY: 1 }],
    ["ArrowDown", { kind: "pan", panX: 0, panY: -1 }],
    ["+", { kind: "zoom", logScale: KEYBOARD_ZOOM_STEP }],
    ["=", { kind: "zoom", logScale: KEYBOARD_ZOOM_STEP }],
    ["-", { kind: "zoom", logScale: -KEYBOARD_ZOOM_STEP }],
    ["_", { kind: "zoom", logScale: -KEYBOARD_ZOOM_STEP }],
    ["[", { kind: "rotate", deltaRotation: -KEYBOARD_ROTATION_STEP }],
    ["]", { kind: "rotate", deltaRotation: KEYBOARD_ROTATION_STEP }],
  ],
);

export interface ShortcutEventInfo {
  readonly key: string;
  readonly hasModifier: boolean;
  readonly repeat: boolean;
  readonly targetTagName: string | undefined;
  readonly isContentEditable?: boolean | undefined;
  readonly isInsidePanel?: boolean | undefined;
}

export interface KeyboardStageMetrics {
  readonly width: number;
  readonly height: number;
  readonly scale: number;
}

export function initializeKeyboardController(
  transport: RenderTransport,
  stage: HTMLElement,
  viewport: Viewport,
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

  globalThis.addEventListener(
    "keydown",
    (event: KeyboardEvent) => {
      const target = event.target instanceof Element ? event.target : undefined;
      const isContentEditable =
        event.target instanceof HTMLElement && event.target.isContentEditable;
      const isInsidePanel = Boolean(target?.closest("#settings-pane"));
      const command = resolveKeyboardCommand(
        {
          key: event.key,
          hasModifier: event.ctrlKey || event.metaKey || event.altKey,
          repeat: event.repeat,
          targetTagName: target?.tagName,
          isContentEditable,
          isInsidePanel,
        },
        readStage,
      );
      if (!command) {
        return;
      }
      event.preventDefault();
      transport.sendClientMessage(command);
    },
    { signal: abort.signal },
  );
  return (): void => {
    abort.abort();
  };
}

export function resolveKeyboardCommand(
  info: ShortcutEventInfo,
  readStage: () => KeyboardStageMetrics,
): ClientMessage | undefined {
  if (info.hasModifier || isEditableTarget(info)) {
    return undefined;
  }
  if (info.key === "r" || info.key === "R") {
    return info.repeat ? undefined : { type: CLIENT_RESET_VIEW };
  }
  if (isCanvasNavigationBlocked(info)) {
    return undefined;
  }
  if (info.key === "Home") {
    return info.repeat ? undefined : { type: CLIENT_RESET_VIEW };
  }
  return resolveNavigationTransform(info.key, readStage);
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
  const action = NAVIGATION_ACTIONS.get(key);
  if (!action) {
    return undefined;
  }
  const stage = readStage();
  if (stage.width <= 0 || stage.height <= 0 || stage.scale <= 0) {
    return undefined;
  }
  if (action.kind === "pan") {
    const panStep =
      Math.max(1, Math.min(stage.width, stage.height) * KEYBOARD_PAN_FRACTION) * stage.scale;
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
