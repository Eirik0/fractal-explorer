mod bit_grid;
mod flood_fill;
mod grid;
mod mariani_silver;
mod sampler;
mod scanline;

use std::sync::Arc;

use flood_fill::{FloodFillOrder, FloodFillWork};
use fractal_core::{CartesianSpace, Point, SafeImageView, TaskControl};
use mariani_silver::MarianiSilverWork;
pub use sampler::YieldBudget;
use sampler::{StepOutcome, TaskContext};
use scanline::ScanlineWork;

use super::config::{RenderConfig, RenderStrategy};
use super::pass::PassMask;

#[derive(Debug)]
pub enum RenderWork {
  FloodFill { work: FloodFillWork },
  MarianiSilver { work: MarianiSilverWork },
  Scanline { work: ScanlineWork },
}

impl RenderWork {
  pub const fn new(image: SafeImageView, strategy: RenderStrategy, passes: PassMask) -> Self {
    let first_pass = passes.first_pass();
    match strategy {
      RenderStrategy::FloodFillBreadthFirst => {
        Self::FloodFill { work: FloodFillWork::new(image, FloodFillOrder::BreadthFirst, first_pass) }
      }
      RenderStrategy::FloodFillDepthFirst => {
        Self::FloodFill { work: FloodFillWork::new(image, FloodFillOrder::DepthFirst, first_pass) }
      }
      RenderStrategy::MarianiSilver => Self::MarianiSilver { work: MarianiSilverWork::new(image, first_pass) },
      RenderStrategy::Scanline => Self::Scanline { work: ScanlineWork::new(image, Point::new(0, 0), first_pass) },
    }
  }

  #[inline]
  pub const fn image(&self) -> &SafeImageView {
    match self {
      Self::FloodFill { work } => work.image(),
      Self::MarianiSilver { work } => work.image(),
      Self::Scanline { work } => work.image(),
    }
  }

  pub fn count_remaining_samples(&self, passes: PassMask) -> u64 {
    match self {
      Self::FloodFill { work } => work.count_remaining_samples(passes),
      Self::MarianiSilver { work } => work.count_remaining_samples(passes),
      Self::Scanline { work } => work.count_remaining_samples(passes),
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
      StepOutcome::Split { left, right } => {
        Self::Split { split: Box::new(SplitWork { left_work: wrap(left), right_work: right.map(wrap) }) }
      }
      StepOutcome::Yield { work } => Self::Yield { work: Box::new(wrap(work)) },
    }
  }
}

impl RenderTask {
  pub fn run(self) -> RenderResult {
    let ctx = TaskContext::new(&self.config, self.cartesian_space, &self.control);
    Self::execute(self.work, &ctx)
  }

  /// Executes this render task cooperatively, yielding back resumable work once `budget` expires.
  pub fn run_with_budget(self, budget: YieldBudget<'_>) -> RenderResult {
    let ctx = TaskContext::with_yield_budget(&self.config, self.cartesian_space, &self.control, budget);
    Self::execute(self.work, &ctx)
  }

  fn execute(work: RenderWork, ctx: &TaskContext<'_>) -> RenderResult {
    match work {
      RenderWork::FloodFill { work } => RenderResult::from_outcome(work.run(ctx), |w| RenderWork::FloodFill { work: w }),
      RenderWork::MarianiSilver { work } => {
        RenderResult::from_outcome(work.run(ctx), |w| RenderWork::MarianiSilver { work: w })
      }
      RenderWork::Scanline { work } => RenderResult::from_outcome(work.run(ctx), |w| RenderWork::Scanline { work: w }),
    }
  }
}

#[cfg(test)]
mod tests {
  use std::cell::Cell;
  use std::collections::VecDeque;

  use fractal_core::{ColorStep, Palette, Rect, Rgb, SafeImage, Size};

  use super::*;
  use crate::fractals::{Fractal, Julia};

  fn render_complete_with_strategy(
    size: Size<u32>,
    bounds: Rect<f64>,
    config: &RenderConfig,
    strategy: RenderStrategy,
  ) -> Vec<u32> {
    let image = Arc::new(SafeImage::new(size));
    let cartesian_space = CartesianSpace::new(size, bounds);
    let work = RenderWork::new(image.as_view(), strategy, config.passes);
    let control = Arc::new(TaskControl::new(work.count_remaining_samples(config.passes), size.area() > 1));
    let mut cfg = config.clone();
    cfg.strategy = strategy;

    let result = RenderTask { config: cfg, work, cartesian_space, control: Arc::clone(&control) }.run();
    assert!(matches!(result, RenderResult::Complete));
    assert_eq!(control.samples_remaining(), 0);
    image.pixels().collect()
  }

  fn run_with_forced_splits(config: &RenderConfig, cartesian_space: CartesianSpace, initial_work: RenderWork) {
    let mut queue = VecDeque::from([(initial_work, 0_u8)]);

    while let Some((work, split_depth)) = queue.pop_front() {
      let can_split = work.image().bounds().size.area() > 1;
      let control = Arc::new(TaskControl::new(work.count_remaining_samples(config.passes), can_split));
      if can_split && split_depth < 3 {
        control.request_split();
      }

      let task = RenderTask { config: config.clone(), work, cartesian_space, control: Arc::clone(&control) };
      match task.run() {
        RenderResult::Complete => assert_eq!(control.samples_remaining(), 0),
        RenderResult::Split { split } => {
          queue.push_back((split.left_work, split_depth + 1));
          if let Some(right_work) = split.right_work {
            queue.push_back((right_work, split_depth + 1));
          }
        }
        RenderResult::Cancelled => panic!("unexpected cancel"),
        RenderResult::Yield { .. } => panic!("unexpected yield"),
      }
    }
  }

  #[test]
  fn test_flood_fill_and_mariani_silver_match_scanline_across_fractals_and_black_palette() {
    let mut config = RenderConfig::new(1);
    config.max_iterations = 64;
    config.palette = Arc::new(Palette::new(&[
      ColorStep { color: Rgb::BLACK, steps: 4 },
      ColorStep { color: Rgb::new(220, 120, 40), steps: 8 },
    ]));

    for (size, bounds, fractal) in [
      (Size::new(29, 23), Rect::new(Point::new(-2.0, -1.5), Size::new(3.0, 3.0)), Fractal::Mandelbrot),
      (
        Size::new(21, 27),
        Rect::new(Point::new(-1.6, -1.6), Size::new(3.2, 3.2)),
        Fractal::Julia { julia: Julia { c: Point::new(-0.8, 0.156) } },
      ),
      (Size::new(16, 16), Rect::new(Point::new(-0.2, -0.2), Size::new(0.4, 0.4)), Fractal::Mandelbrot),
    ] {
      config.fractal = fractal;
      let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
      for strategy in
        [RenderStrategy::FloodFillBreadthFirst, RenderStrategy::FloodFillDepthFirst, RenderStrategy::MarianiSilver]
      {
        assert_eq!(render_complete_with_strategy(size, bounds, &config, strategy), expected);
      }
    }
  }

  #[test]
  fn test_flood_fill_mid_pass_splits_preserve_exact_pixels() {
    let mut config = RenderConfig::new(4);
    config.max_iterations = 48;
    let size = Size::new(20, 14);
    let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
    let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
    let cartesian_space = CartesianSpace::new(size, bounds);

    for order in [FloodFillOrder::BreadthFirst, FloodFillOrder::DepthFirst] {
      let coarse_image = Arc::new(SafeImage::new(size));
      run_with_forced_splits(
        &config,
        cartesian_space,
        RenderWork::FloodFill { work: FloodFillWork::new(coarse_image.as_view(), order, 1) },
      );
      assert_eq!(coarse_image.pixels().collect::<Vec<_>>(), expected);

      let final_image = Arc::new(SafeImage::new(size));
      let seed_control = TaskControl::new(u64::MAX, true);
      let seed_ctx = TaskContext::new(&config, cartesian_space, &seed_control);
      let final_work =
        FloodFillWork::new_seeded_for_test(final_image.as_view(), order, config.passes.last_pass(), &seed_ctx, 45);
      run_with_forced_splits(&config, cartesian_space, RenderWork::FloodFill { work: final_work });
      assert_eq!(final_image.pixels().collect::<Vec<_>>(), expected);
    }
  }

  #[test]
  fn test_mariani_silver_mid_pass_splits_and_final_pass_crop_preserve_exact_pixels() {
    let mut config = RenderConfig::new(4);
    config.max_iterations = 48;
    let size = Size::new(20, 14);
    let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
    let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
    let cartesian_space = CartesianSpace::new(size, bounds);

    let coarse_image = Arc::new(SafeImage::new(size));
    run_with_forced_splits(
      &config,
      cartesian_space,
      RenderWork::MarianiSilver { work: MarianiSilverWork::new(coarse_image.as_view(), 1) },
    );
    assert_eq!(coarse_image.pixels().collect::<Vec<_>>(), expected);

    let final_image = Arc::new(SafeImage::new(size));
    let seed_control = TaskControl::new(u64::MAX, true);
    let seed_ctx = TaskContext::new(&config, cartesian_space, &seed_control);
    let final_work = MarianiSilverWork::new_seeded_for_test(final_image.as_view(), config.passes.last_pass(), &seed_ctx, 3);
    run_with_forced_splits(&config, cartesian_space, RenderWork::MarianiSilver { work: final_work });
    assert_eq!(final_image.pixels().collect::<Vec<_>>(), expected);
  }

  #[test]
  fn test_custom_pass_masks_and_4096x_pass_match_scanline_under_splits() {
    let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));

    for (size, passes) in [
      (Size::new(16, 16), PassMask::new(1 << 3)),
      (Size::new(12, 10), PassMask::new(1 << 5)),
      (Size::new(12, 10), PassMask::new((1 << 2) | (1 << 6))),
    ] {
      let cartesian_space = CartesianSpace::new(size, bounds);
      let mut config = RenderConfig::new(4);
      config.max_iterations = 32;
      config.passes = passes;
      let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);

      for strategy in [
        RenderStrategy::FloodFillBreadthFirst,
        RenderStrategy::FloodFillDepthFirst,
        RenderStrategy::MarianiSilver,
        RenderStrategy::Scanline,
      ] {
        let image = Arc::new(SafeImage::new(size));
        run_with_forced_splits(&config, cartesian_space, RenderWork::new(image.as_view(), strategy, passes));
        assert_eq!(image.pixels().collect::<Vec<_>>(), expected);
      }
    }

    let mut ultra_config = RenderConfig::new(1);
    ultra_config.max_iterations = 16;
    ultra_config.passes = PassMask::new(1 << 11);
    let ultra_pixels = render_complete_with_strategy(Size::new(2, 2), bounds, &ultra_config, RenderStrategy::Scanline);
    assert_eq!(ultra_pixels.len(), 4);
    assert!(ultra_pixels.iter().all(|&pixel| pixel != 0));
  }

  #[test]
  fn test_cooperative_yield_resumes_all_strategies_to_exact_pixels() {
    let size = Size::new(20, 14);
    let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
    let mut config = RenderConfig::new(1);
    config.max_iterations = 48;
    config.passes = PassMask::new((1 << 4) | (1 << 5) | (1 << 6));
    let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
    let cartesian_space = CartesianSpace::new(size, bounds);

    for strategy in [
      RenderStrategy::Scanline,
      RenderStrategy::FloodFillBreadthFirst,
      RenderStrategy::FloodFillDepthFirst,
      RenderStrategy::MarianiSilver,
    ] {
      let image = Arc::new(SafeImage::new(size));
      let mut work = RenderWork::new(image.as_view(), strategy, config.passes);
      let mut yields = 0_u32;
      let ticks = Cell::new(0_u64);
      let clock = || {
        let next = ticks.get() + 1;
        ticks.set(next);
        next
      };

      loop {
        let control = Arc::new(TaskControl::new(work.count_remaining_samples(config.passes), false));
        let deadline = ticks.get() + 1;
        let task = RenderTask { config: config.clone(), work, cartesian_space, control: Arc::clone(&control) };
        match task.run_with_budget(YieldBudget::new(deadline, &clock)) {
          RenderResult::Complete => {
            assert_eq!(control.samples_remaining(), 0);
            break;
          }
          RenderResult::Yield { work: remaining } => {
            yields += 1;
            work = *remaining;
          }
          RenderResult::Split { .. } => panic!("unexpected split during cooperative yield"),
          RenderResult::Cancelled => panic!("unexpected cancel during cooperative yield"),
        }
      }

      assert!(yields > 0, "expected cooperative yields for {strategy:?}");
      assert_eq!(image.pixels().collect::<Vec<_>>(), expected);
    }
  }
}
