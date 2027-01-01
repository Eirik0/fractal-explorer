#![forbid(unsafe_code)]

mod config;
mod coordinator;
mod frame;
mod pass;
mod task;
mod valid_rects;
mod viewport;
mod wake;

pub use self::config::{MAX_ITERATIONS, MIN_ITERATIONS, RenderConfig, RenderStrategy};
pub use self::coordinator::{
  BeginCommand,
  PendingBatch,
  RenderCommand,
  RenderCoordinator,
  WorkerAssignment,
};
pub use self::frame::{ActiveWorker, FrameCursor, FrameState, FrameUpdate, OverlayRect};
pub use self::pass::{PASS_COUNT, PassMask};
pub use self::task::{RenderResult, RenderTask, RenderWork, SplitWork, YieldBudget};
pub use self::wake::FrameWakeLatch;

#[cfg(test)]
mod testing;
