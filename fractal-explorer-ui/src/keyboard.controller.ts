import { type WorkerMessage } from "./api.ts";
import * as Message from "./message.types.ts";

export function isResetViewShortcut(
  key: string,
  hasModifier: boolean,
  repeat: boolean,
  targetTagName: string | undefined,
): boolean {
  if (hasModifier || repeat) return false;
  if (targetTagName === "INPUT" || targetTagName === "SELECT") return false;
  return key === "r" || key === "R" || key === "Home";
}

export function initializeKeyboardController(worker: Worker): void {
  globalThis.addEventListener("keydown", (event: KeyboardEvent) => {
    const targetTagName = event.target instanceof Element ? event.target.tagName : undefined;
    if (!isResetViewShortcut(event.key, event.ctrlKey || event.metaKey || event.altKey, event.repeat, targetTagName)) return;
    event.preventDefault();
    const message: WorkerMessage = { type: Message.RESET_VIEW };
    worker.postMessage(message);
  });
}
