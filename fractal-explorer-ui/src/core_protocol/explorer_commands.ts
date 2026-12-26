import { type AppStateStore } from "./app_state.ts";
import { CLIENT_RESET_VIEW, type FractalDescriptor } from "./protocol_api.ts";
import { type RenderTransport } from "./render_transport.ts";

export class ExplorerCommands {
  readonly #store: AppStateStore;
  readonly #transport: RenderTransport;

  constructor(store: AppStateStore, transport: RenderTransport) {
    this.#store = store;
    this.#transport = transport;
  }

  public setFractalKind(kind: FractalDescriptor["fractal"]): void {
    if (this.#store.getSnapshot().fractal.fractal === kind) {
      return;
    }
    this.#store.setFractalKind(kind);
    this.#transport.sendClientMessage({ type: CLIENT_RESET_VIEW });
  }

  public resetView(): void {
    this.#transport.sendClientMessage({ type: CLIENT_RESET_VIEW });
  }
}
