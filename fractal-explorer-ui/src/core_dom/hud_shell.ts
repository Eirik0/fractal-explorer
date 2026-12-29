import { assert } from "../core_protocol/assert.ts";
import { type RenderStatusSnapshot } from "../core_protocol/transport_api.ts";
import {
  type ExplorerUiHandle,
  type MountExplorerUiOptions,
  mountExplorerUi,
} from "./explorer_ui.ts";
import { formatRenderStatus } from "./hud/render_status_format.ts";
import { type PersistentActionNotice } from "./hud/status_alerts_dom.ts";
import { type StatusBarDom, createStatusBarDom } from "./hud/status_bar_dom.ts";
import { type WakeLockHandle, createWakeLockController } from "./wake_lock.ts";

export interface ExplorerHudShellOptions {
  readonly onActionClick?: (() => void) | undefined;
}

export type MountExplorerOptions = Omit<MountExplorerUiOptions, "showToast">;

export interface ExplorerHudShell {
  readonly actionNotice: PersistentActionNotice;
  readonly showDismissibleNotice: (text: string) => void;
  readonly setRenderStatus: (status: RenderStatusSnapshot) => void;
  readonly mountExplorer: (options: MountExplorerOptions) => void;
  readonly dispose: () => void;
}

export function createExplorerHudShell(options?: ExplorerHudShellOptions): ExplorerHudShell {
  return new ExplorerHudShellView(options);
}

class ExplorerHudShellView implements ExplorerHudShell {
  public readonly actionNotice: PersistentActionNotice;

  readonly #statusBar: StatusBarDom;
  readonly #wakeLock: WakeLockHandle;

  #explorerUi: ExplorerUiHandle | undefined = undefined;
  #disposed = false;

  constructor(options?: ExplorerHudShellOptions) {
    const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane");
    assert(settingsPane, "Required #settings-pane element not found in the DOM");
    this.#statusBar = createStatusBarDom(
      options?.onActionClick ? { onActionClick: options.onActionClick } : undefined,
    );
    settingsPane.before(this.#statusBar.element);
    this.#wakeLock = createWakeLockController();
    this.actionNotice = this.#statusBar.actionNotice;
  }

  public showDismissibleNotice(text: string): void {
    this.#statusBar.showDismissibleNotice(text);
  }

  public setRenderStatus(status: RenderStatusSnapshot): void {
    this.#wakeLock.setActive(status.progress.active);
    const formatted = formatRenderStatus(status);
    this.#statusBar.setRenderStatus(formatted.progress);
    this.#explorerUi?.setRenderStatus(formatted);
  }

  public mountExplorer(options: MountExplorerOptions): void {
    assert(!this.#disposed, "Cannot mount explorer UI on a disposed HUD shell");
    assert(this.#explorerUi === undefined, "Explorer UI is already mounted on this HUD shell");
    this.#explorerUi = mountExplorerUi({
      ...options,
      showToast: text => {
        this.#statusBar.showToast(text);
      },
    });
  }

  public dispose(): void {
    if (this.#disposed) {
      return;
    }
    this.#disposed = true;
    this.#explorerUi?.dispose();
    this.#explorerUi = undefined;
    this.#wakeLock.dispose();
    this.#statusBar.dispose();
  }
}
