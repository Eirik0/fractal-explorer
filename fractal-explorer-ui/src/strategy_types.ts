export const SCANLINE = "0";
export const FLOOD_FILL_BREADTH_FIRST = "1";
export const FLOOD_FILL_DEPTH_FIRST = "2";
export const MARIANI_SILVER = "3";

export type RenderStrategyType =
  | typeof SCANLINE
  | typeof FLOOD_FILL_BREADTH_FIRST
  | typeof FLOOD_FILL_DEPTH_FIRST
  | typeof MARIANI_SILVER;
