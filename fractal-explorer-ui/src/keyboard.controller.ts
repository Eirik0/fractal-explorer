import { type WorkerMessage } from "./api.ts";
import * as Message from "./message.types.ts";

export interface ShortcutEventInfo {
  readonly key_: string;
  readonly hasModifier_: boolean;
  readonly repeat_: boolean;
  readonly targetTagName_: string | undefined;
  readonly isContentEditable_?: boolean | undefined;
  readonly isInsidePanel_?: boolean | undefined;
}

export function isResetViewShortcut(info: ShortcutEventInfo): boolean {
  if (info.hasModifier_ || info.repeat_ || info.isContentEditable_) return false;
  const tag = info.targetTagName_;
  if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") return false;
  if (info.key_ === "Home") return !info.isInsidePanel_ && tag !== "BUTTON";
  return info.key_ === "r" || info.key_ === "R";
}

export function initializeKeyboardController(worker: Worker): void {
  globalThis.addEventListener("keydown", (event: KeyboardEvent) => {
    const target = event.target instanceof Element ? event.target : undefined;
    const isContentEditable = event.target instanceof HTMLElement && event.target.isContentEditable;
    const isInsidePanel = Boolean(target?.closest("#settings-pane"));
    const isShortcut = isResetViewShortcut({
      key_: event.key,
      hasModifier_: event.ctrlKey || event.metaKey || event.altKey,
      repeat_: event.repeat,
      targetTagName_: target?.tagName,
      isContentEditable_: isContentEditable,
      isInsidePanel_: isInsidePanel,
    });
    if (!isShortcut) return;
    event.preventDefault();
    const message: WorkerMessage = { type: Message.RESET_VIEW };
    worker.postMessage(message);
  });
}
