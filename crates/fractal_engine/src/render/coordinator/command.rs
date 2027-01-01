use fractal_core::{Size, ViewTransform, ViewportView};

use crate::render::config::RenderConfig;
use crate::render::task::RenderTask;

#[derive(Clone, Debug)]
pub enum RenderCommand {
  SetSize { size: Size<u32> },
  TransformView { transform: ViewTransform },
  SetView { view: ViewportView },
  ResetView,
  SetConfig { config: RenderConfig },
}

#[derive(Debug)]
pub struct WorkerAssignment {
  pub worker_id: usize,
  pub task: RenderTask,
}

/// Result of [`crate::render::RenderCoordinator::begin_command`], enforcing explicit
/// `acknowledged_seq` propagation on spatial/config no-ops across all runtime hosts.
#[derive(Debug)]
#[must_use]
pub enum BeginCommand {
  Drain { batch: PendingBatch },
  AcknowledgeNoOp { seq: u32 },
}

/// Coalesces resize, camera, config, and pause bursts while in-flight workers drain after
/// cancellation.
#[derive(Debug)]
#[must_use]
pub struct PendingBatch {
  pub(super) pending_space_size: Option<Size<u32>>,
  pub(super) acknowledged_seq: Option<u32>,
  pub(super) pan_shift: Option<(i32, i32)>,
  pub(super) should_render: bool,
}

impl PendingBatch {
  pub const fn pause(&mut self) {
    self.should_render = false;
    self.pan_shift = None;
  }

  pub const fn reset_acknowledged_seq(&mut self) {
    if self.acknowledged_seq.is_some() {
      self.acknowledged_seq = Some(0);
    }
  }

  pub(super) const fn from_size(seq: u32, size: Size<u32>) -> Self {
    Self {
      pending_space_size: Some(size),
      acknowledged_seq: Some(seq),
      pan_shift: None,
      should_render: true,
    }
  }

  pub(super) const fn render(seq: u32, pan_shift: Option<(i32, i32)>) -> Self {
    Self { pending_space_size: None, acknowledged_seq: Some(seq), pan_shift, should_render: true }
  }

  pub(super) const fn paused() -> Self {
    Self { pending_space_size: None, acknowledged_seq: None, pan_shift: None, should_render: false }
  }
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;
