import {
  type ColorStep,
  type FractalDescriptor,
  type RenderStrategyDescriptor,
  type ThreadConfig,
} from "./protocol_api.ts";
import { type IndicatorSettings } from "./transport_api.ts";

export const MIN_PANEL_OPACITY = 0;
export const MAX_PANEL_OPACITY = 100;
export const DEFAULT_PANEL_OPACITY = 50;
export const MIN_PANEL_BLUR_PX = 0;
export const MAX_PANEL_BLUR_PX = 16;
export const DEFAULT_PANEL_BLUR_PX = 4;
export const MIN_PANEL_TEXT_SHADOW_OPACITY = 0;
export const MAX_PANEL_TEXT_SHADOW_OPACITY = 100;
export const DEFAULT_PANEL_TEXT_SHADOW_OPACITY = 80;
export const MIN_PANEL_BORDER_OPACITY = 0;
export const MAX_PANEL_BORDER_OPACITY = 100;
export const DEFAULT_PANEL_BORDER_OPACITY = 20;
export const DEFAULT_PANEL_BACKGROUND_COLOR = "#1e1e1e";
export const DEFAULT_PANEL_FOREGROUND_COLOR = "#ffffff";
export const DEFAULT_JULIA_CX = -0.8;
export const DEFAULT_JULIA_CY = 0.156;

export interface PanelThemeState {
  readonly opacity: number;
  readonly blurPx: number;
  readonly textShadowOpacity: number;
  readonly borderOpacity: number;
  readonly background: string;
  readonly foreground: string;
}

export interface JuliaParams {
  readonly cx: number;
  readonly cy: number;
}

export interface AppStateSnapshot {
  readonly panelTheme: PanelThemeState;
  readonly highDpi: boolean;
  readonly indicators: IndicatorSettings;
  readonly fractal: FractalDescriptor;
  readonly lastJulia: JuliaParams;
  readonly maxIterations: number;
  readonly strategy: RenderStrategyDescriptor;
  readonly passMask: number;
  readonly threads: ThreadConfig;
  readonly palette: readonly ColorStep[];
  readonly selectedColorIndex: number | undefined;
}
