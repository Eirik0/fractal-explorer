#![forbid(unsafe_code)]

mod fractals;
mod render;

pub use fractals::{Fractal, Julia};
pub use render::{
  FrameSnapshot,
  FrameState,
  INITIAL_BOUNDS,
  MAX_ITERATIONS,
  PASSES,
  PassMask,
  RenderConfig,
  RenderPass,
  RenderResult,
  RenderStrategy,
  RenderTask,
  RenderWork,
  SplitLine,
  SplitWork,
  ViewportState,
  YieldBudget,
  ZOOM_SENSITIVITY,
  cropped_regions,
  partition_viewport,
};
