import { type AppStateStore } from "../core_protocol/app_state.ts";
import { type RenderTransport } from "../core_protocol/render_transport.ts";
import { initializeKeyboardController } from "./input/keyboard_controller.ts";
import { initializePointerController } from "./input/pointer_controller.ts";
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
  const disposePointer = initializePointerController(
    options.transport,
    options.viewportStage,
    viewport,
  );
  const disposeKeyboard = initializeKeyboardController(
    options.transport,
    options.viewportStage,
    viewport,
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
    disposePointer();
    viewport.dispose();
  };
}
