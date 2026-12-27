import { type AppStateStore } from "./app_state.ts";
import {
  CLIENT_RESET_VIEW,
  CLIENT_SET_VIEW,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  type FractalDescriptor,
  type PresetDescriptor,
} from "./protocol_api.ts";
import { type RenderTransport } from "./render_transport.ts";

export const FRACTAL_FAMILY_LABELS: Readonly<Record<FractalDescriptor["fractal"], string>> = {
  [FRACTAL_MANDELBROT]: "Mandelbrot",
  [FRACTAL_JULIA]: "Julia",
};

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

  public applyPreset(preset: PresetDescriptor): void {
    this.#store.setFractal(preset.fractal);
    this.#transport.sendClientMessage({
      type: CLIENT_SET_VIEW,
      centerX: preset.view.centerX,
      centerY: preset.view.centerY,
      span: preset.view.span,
      rotation: preset.view.rotation,
    });
  }

  public resetView(): void {
    this.#transport.sendClientMessage({ type: CLIENT_RESET_VIEW });
  }
}
