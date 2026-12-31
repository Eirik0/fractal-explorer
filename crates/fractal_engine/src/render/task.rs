mod bit_grid;
mod context;
mod flood_fill;
mod grid;
mod mariani_silver;
mod sampler;
mod scanline;

use std::sync::Arc;

use fractal_core::{CartesianSpace, Point, SafeImageView, TaskControl};

pub use self::context::YieldBudget;
use self::context::{StepOutcome, TaskContext, TaskMode};
use self::flood_fill::{FloodFillOrder, FloodFillWork};
use self::mariani_silver::MarianiSilverWork;
use self::scanline::ScanlineWork;
use super::config::{RenderConfig, RenderStrategy};
use super::pass::PassMask;
use super::wake::FrameWakeLatch;

#[derive(Debug)]
enum RenderWorkKind {
  FloodFill { work: FloodFillWork },
  MarianiSilver { work: MarianiSilverWork },
  Scanline { work: ScanlineWork },
}

#[derive(Debug)]
pub struct RenderWork(RenderWorkKind);

impl RenderWork {
  #[must_use]
  pub const fn new(image: SafeImageView, strategy: RenderStrategy, passes: PassMask) -> Self {
    let first_pass = passes.first_pass();
    let kind = match strategy {
      RenderStrategy::FloodFillBreadthFirst => RenderWorkKind::FloodFill {
        work: FloodFillWork::new(image, FloodFillOrder::BreadthFirst, first_pass),
      },
      RenderStrategy::FloodFillDepthFirst => RenderWorkKind::FloodFill {
        work: FloodFillWork::new(image, FloodFillOrder::DepthFirst, first_pass),
      },
      RenderStrategy::MarianiSilver => {
        RenderWorkKind::MarianiSilver { work: MarianiSilverWork::new(image, first_pass) }
      }
      RenderStrategy::Scanline => {
        RenderWorkKind::Scanline { work: ScanlineWork::new(image, Point::new(0, 0), first_pass) }
      }
    };
    Self(kind)
  }

  #[must_use]
  pub const fn image(&self) -> &SafeImageView {
    match &self.0 {
      RenderWorkKind::FloodFill { work } => work.image(),
      RenderWorkKind::MarianiSilver { work } => work.image(),
      RenderWorkKind::Scanline { work } => work.image(),
    }
  }

  #[must_use]
  pub fn current_pass(&self) -> u8 {
    let pass_index = match &self.0 {
      RenderWorkKind::FloodFill { work } => work.pass_index(),
      RenderWorkKind::MarianiSilver { work } => work.pass_index(),
      RenderWorkKind::Scanline { work } => work.pass_index(),
    };
    u8::try_from(pass_index).expect("pass index fits in u8")
  }

  #[must_use]
  pub fn count_remaining_samples(&self, passes: PassMask) -> u64 {
    match &self.0 {
      RenderWorkKind::FloodFill { work } => work.count_remaining_samples(passes),
      RenderWorkKind::MarianiSilver { work } => work.count_remaining_samples(passes),
      RenderWorkKind::Scanline { work } => work.count_remaining_samples(passes),
    }
  }
}

#[derive(Debug)]
pub struct RenderTask {
  pub config: RenderConfig,
  pub work: RenderWork,
  pub cartesian_space: CartesianSpace,
  pub control: Arc<TaskControl>,
}

#[derive(Debug)]
pub struct SplitWork {
  pub(super) left_work: RenderWork,
  pub(super) right_work: Option<RenderWork>,
}

#[derive(Debug)]
#[must_use]
pub enum RenderResult {
  Cancelled,
  Complete,
  Split { split: Box<SplitWork> },
  Yield { work: Box<RenderWork> },
}

impl RenderResult {
  fn from_outcome<W>(outcome: StepOutcome<W>, wrap: impl Fn(W) -> RenderWork) -> Self {
    match outcome {
      StepOutcome::Complete => Self::Complete,
      StepOutcome::Cancelled => Self::Cancelled,
      StepOutcome::Split { left, right } => Self::Split {
        split: Box::new(SplitWork { left_work: wrap(left), right_work: right.map(wrap) }),
      },
      StepOutcome::Yield { work } => Self::Yield { work: Box::new(wrap(work)) },
    }
  }
}

impl RenderTask {
  pub fn run(self) -> RenderResult {
    let context =
      TaskContext::new(&self.config, self.cartesian_space, &self.control, TaskMode::Unbounded);
    Self::execute(self.work, &context)
  }

  /// Executes this render task and triggers an armed host [`FrameWakeLatch`] whenever dirty tiles
  /// are flushed or the active pass advances.
  pub fn run_with_wake_latch(self, wake_latch: &FrameWakeLatch) -> RenderResult {
    let context = TaskContext::new(
      &self.config,
      self.cartesian_space,
      &self.control,
      TaskMode::WakeLatch { latch: wake_latch },
    );
    Self::execute(self.work, &context)
  }

  /// Executes this render task cooperatively, yielding back resumable work once `budget` expires.
  pub fn run_with_budget(self, budget: YieldBudget<'_>) -> RenderResult {
    let context = TaskContext::new(
      &self.config,
      self.cartesian_space,
      &self.control,
      TaskMode::Cooperative { budget },
    );
    Self::execute(self.work, &context)
  }

  fn execute(work: RenderWork, context: &TaskContext<'_>) -> RenderResult {
    match work.0 {
      RenderWorkKind::FloodFill { work } => RenderResult::from_outcome(work.run(context), |w| {
        RenderWork(RenderWorkKind::FloodFill { work: w })
      }),
      RenderWorkKind::MarianiSilver { work } => {
        RenderResult::from_outcome(work.run(context), |w| {
          RenderWork(RenderWorkKind::MarianiSilver { work: w })
        })
      }
      RenderWorkKind::Scanline { work } => RenderResult::from_outcome(work.run(context), |w| {
        RenderWork(RenderWorkKind::Scanline { work: w })
      }),
    }
  }
}

#[cfg(test)]
#[path = "task_test.rs"]
mod tests;
