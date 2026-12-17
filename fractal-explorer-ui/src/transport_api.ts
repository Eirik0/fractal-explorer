export interface OverlayResize {
  readonly width: number;
  readonly height: number;
  readonly pixelRatio: number;
}

export interface IndicatorSettings {
  readonly renderIndicator: boolean;
  readonly splitIndicator: boolean;
  readonly completionIndicator: boolean;
}
