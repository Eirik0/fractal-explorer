mod flood_fill;
mod grid;
mod mariani_silver;
mod sampler;
mod scanline;

use std::sync::Arc;

use flood_fill::{FloodFillOrder, FloodFillTask, FloodFillWork};
use mariani_silver::{MarianiSilverTask, MarianiSilverWork};
pub use sampler::{TaskControl, interrupt};
use scanline::{ScanlineTask, ScanlineWork};

use super::config::{RenderConfig, RenderStrategy};
use crate::cartesian_space::{CartesianSpace, Point};
use crate::safe_image::SafeImageView;
use crate::thread_worker::Task;

#[derive(Debug)]
pub enum RenderWork {
  FloodFill { work: FloodFillWork },
  MarianiSilver { work: MarianiSilverWork },
  Scanline { work: ScanlineWork },
}

impl RenderWork {
  pub const fn new(image: SafeImageView, strategy: RenderStrategy) -> Self {
    match strategy {
      RenderStrategy::FloodFillBreadthFirst => {
        Self::FloodFill { work: FloodFillWork::new(image, FloodFillOrder::BreadthFirst, 0) }
      }
      RenderStrategy::FloodFillDepthFirst => {
        Self::FloodFill { work: FloodFillWork::new(image, FloodFillOrder::DepthFirst, 0) }
      }
      RenderStrategy::MarianiSilver => Self::MarianiSilver { work: MarianiSilverWork::new(image, 0) },
      RenderStrategy::Scanline => Self::Scanline { work: ScanlineWork::new(image, Point::new(0, 0), 0) },
    }
  }

  pub const fn image(&self) -> &SafeImageView {
    match self {
      Self::FloodFill { work } => work.image(),
      Self::MarianiSilver { work } => work.image(),
      Self::Scanline { work } => work.image(),
    }
  }

  pub fn count_remaining_samples(&self) -> u64 {
    match self {
      Self::FloodFill { work } => work.count_remaining_samples(),
      Self::MarianiSilver { work } => work.count_remaining_samples(),
      Self::Scanline { work } => work.count_remaining_samples(),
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
  pub left_work: RenderWork,
  pub right_work: Option<RenderWork>,
}

#[derive(Debug)]
pub enum RenderResult {
  Split { split: Box<SplitWork> },
  Complete,
  Cancelled,
}

impl RenderResult {
  fn split(left_work: RenderWork, right_work: Option<RenderWork>) -> Self {
    Self::Split { split: Box::new(SplitWork { left_work, right_work }) }
  }
}

impl Task for RenderTask {
  type Output = RenderResult;

  fn run(self) -> Self::Output {
    match self.work {
      RenderWork::FloodFill { work } => {
        FloodFillTask { config: self.config, work, cartesian_space: self.cartesian_space, control: self.control }.run()
      }
      RenderWork::MarianiSilver { work } => {
        MarianiSilverTask { config: self.config, work, cartesian_space: self.cartesian_space, control: self.control }.run()
      }
      RenderWork::Scanline { work } => {
        ScanlineTask { config: self.config, work, cartesian_space: self.cartesian_space, control: self.control }.run()
      }
    }
  }
}
