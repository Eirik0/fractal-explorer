import { CLIENT_RESET_VIEW } from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";

export interface ShortcutEventInfo {
  readonly key: string;
  readonly hasModifier: boolean;
  readonly repeat: boolean;
  readonly targetTagName: string | undefined;
  readonly isContentEditable?: boolean | undefined;
  readonly isInsidePanel?: boolean | undefined;
}

export function initializeKeyboardController(transport: RenderTransport): () => void {
  const abort = new AbortController();
  globalThis.addEventListener(
    "keydown",
    (event: KeyboardEvent) => {
      const target = event.target instanceof Element ? event.target : undefined;
      const isContentEditable =
        event.target instanceof HTMLElement && event.target.isContentEditable;
      const isInsidePanel = Boolean(target?.closest("#settings-pane"));
      const isShortcut = isResetViewShortcut({
        key: event.key,
        hasModifier: event.ctrlKey || event.metaKey || event.altKey,
        repeat: event.repeat,
        targetTagName: target?.tagName,
        isContentEditable,
        isInsidePanel,
      });
      if (!isShortcut) return;
      event.preventDefault();
      transport.sendClientMessage({ type: CLIENT_RESET_VIEW });
    },
    { signal: abort.signal },
  );
  return (): void => {
    abort.abort();
  };
}

export function isResetViewShortcut(info: ShortcutEventInfo): boolean {
  if (info.hasModifier || info.repeat || info.isContentEditable) return false;
  const tag = info.targetTagName;
  if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") return false;
  if (info.key === "Home") return !info.isInsidePanel && tag !== "BUTTON";
  return info.key === "r" || info.key === "R";
}
