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
use self::context::{StepOutcome, TaskContext};
use self::flood_fill::{FloodFillOrder, FloodFillWork};
use self::mariani_silver::MarianiSilverWork;
use self::scanline::ScanlineWork;
use super::config::{RenderConfig, RenderStrategy};
use super::pass::PassMask;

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
    let ctx = TaskContext::new(&self.config, self.cartesian_space, &self.control, None);
    Self::execute(self.work, &ctx)
  }

  /// Executes this render task cooperatively, yielding back resumable work once `budget` expires.
  pub fn run_with_budget(self, budget: YieldBudget<'_>) -> RenderResult {
    let ctx = TaskContext::new(&self.config, self.cartesian_space, &self.control, Some(budget));
    Self::execute(self.work, &ctx)
  }

  fn execute(work: RenderWork, ctx: &TaskContext<'_>) -> RenderResult {
    match work.0 {
      RenderWorkKind::FloodFill { work } => RenderResult::from_outcome(work.run(ctx), |w| {
        RenderWork(RenderWorkKind::FloodFill { work: w })
      }),
      RenderWorkKind::MarianiSilver { work } => RenderResult::from_outcome(work.run(ctx), |w| {
        RenderWork(RenderWorkKind::MarianiSilver { work: w })
      }),
      RenderWorkKind::Scanline { work } => RenderResult::from_outcome(work.run(ctx), |w| {
        RenderWork(RenderWorkKind::Scanline { work: w })
      }),
    }
  }
}

#[cfg(test)]
mod tests {
  use std::cell::Cell;
  use std::collections::VecDeque;
  use std::num::NonZeroU32;

  use fractal_core::{ColorStep, Palette, Rect, Rgb, SafeImage, Size};

  use super::*;
  use crate::fractals::{Fractal, Julia};

  fn nz(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("non-zero")
  }

  fn render_complete_with_strategy(
    size: Size<u32>,
    bounds: Rect<f64>,
    config: &RenderConfig,
    strategy: RenderStrategy,
  ) -> Vec<u32> {
    let image = Arc::new(SafeImage::new(size));
    let cartesian_space = CartesianSpace::new(size, bounds);
    let work = RenderWork::new(image.as_view(), strategy, config.passes);
    let control =
      Arc::new(TaskControl::new(work.count_remaining_samples(config.passes), size.area() > 1));
    let mut cfg = config.clone();
    cfg.strategy = strategy;

    let result =
      RenderTask { config: cfg, work, cartesian_space, control: Arc::clone(&control) }.run();
    assert!(matches!(result, RenderResult::Complete));
    assert_eq!(control.samples_remaining(), 0);
    image.pixels().collect()
  }

  fn run_with_forced_splits(
    config: &RenderConfig,
    cartesian_space: CartesianSpace,
    initial_work: RenderWork,
  ) {
    let mut queue = VecDeque::from([(initial_work, 0_u8)]);

    while let Some((work, split_depth)) = queue.pop_front() {
      let can_split = work.image().bounds().size.area() > 1;
      let control =
        Arc::new(TaskControl::new(work.count_remaining_samples(config.passes), can_split));
      if can_split && split_depth < 3 {
        control.request_split();
      }

      let task =
        RenderTask { config: config.clone(), work, cartesian_space, control: Arc::clone(&control) };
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
    let mut config = RenderConfig::new(NonZeroU32::MIN);
    config.max_iterations = 64;
    config.palette = Arc::new(Palette::new(&[
      ColorStep { color: Rgb::BLACK, steps: 4 },
      ColorStep { color: Rgb::new(220, 120, 40), steps: 8 },
    ]));

    for (size, bounds, fractal) in [
      (
        Size::new(29, 23),
        Rect::new(Point::new(-2.0, -1.5), Size::new(3.0, 3.0)),
        Fractal::Mandelbrot,
      ),
      (
        Size::new(21, 27),
        Rect::new(Point::new(-1.6, -1.6), Size::new(3.2, 3.2)),
        Fractal::Julia { julia: Julia { c: Point::new(-0.8, 0.156) } },
      ),
      (
        Size::new(16, 16),
        Rect::new(Point::new(-0.2, -0.2), Size::new(0.4, 0.4)),
        Fractal::Mandelbrot,
      ),
    ] {
      config.fractal = fractal;
      let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
      for strategy in [
        RenderStrategy::FloodFillBreadthFirst,
        RenderStrategy::FloodFillDepthFirst,
        RenderStrategy::MarianiSilver,
      ] {
        assert_eq!(render_complete_with_strategy(size, bounds, &config, strategy), expected);
      }
    }
  }

  #[test]
  fn test_flood_fill_mid_pass_splits_preserve_exact_pixels() {
    let mut config = RenderConfig::new(nz(4));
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
        RenderWork(RenderWorkKind::FloodFill {
          work: FloodFillWork::new(coarse_image.as_view(), order, 1),
        }),
      );
      assert_eq!(coarse_image.pixels().collect::<Vec<_>>(), expected);

      let final_image = Arc::new(SafeImage::new(size));
      let seed_control = TaskControl::new(u64::MAX, true);
      let seed_ctx = TaskContext::new(&config, cartesian_space, &seed_control, None);
      let final_work = FloodFillWork::new_seeded_for_test(
        final_image.as_view(),
        order,
        config.passes.last_pass(),
        &seed_ctx,
        45,
      );
      run_with_forced_splits(
        &config,
        cartesian_space,
        RenderWork(RenderWorkKind::FloodFill { work: final_work }),
      );
      assert_eq!(final_image.pixels().collect::<Vec<_>>(), expected);
    }
  }

  #[test]
  fn test_mariani_silver_mid_pass_splits_and_final_pass_crop_preserve_exact_pixels() {
    let mut config = RenderConfig::new(nz(4));
    config.max_iterations = 48;
    let size = Size::new(20, 14);
    let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
    let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
    let cartesian_space = CartesianSpace::new(size, bounds);

    let coarse_image = Arc::new(SafeImage::new(size));
    run_with_forced_splits(
      &config,
      cartesian_space,
      RenderWork(RenderWorkKind::MarianiSilver {
        work: MarianiSilverWork::new(coarse_image.as_view(), 1),
      }),
    );
    assert_eq!(coarse_image.pixels().collect::<Vec<_>>(), expected);

    let final_image = Arc::new(SafeImage::new(size));
    let seed_control = TaskControl::new(u64::MAX, true);
    let seed_ctx = TaskContext::new(&config, cartesian_space, &seed_control, None);
    let final_work = MarianiSilverWork::new_seeded_for_test(
      final_image.as_view(),
      config.passes.last_pass(),
      &seed_ctx,
      3,
    );
    run_with_forced_splits(
      &config,
      cartesian_space,
      RenderWork(RenderWorkKind::MarianiSilver { work: final_work }),
    );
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
      let mut config = RenderConfig::new(nz(4));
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
        run_with_forced_splits(
          &config,
          cartesian_space,
          RenderWork::new(image.as_view(), strategy, passes),
        );
        assert_eq!(image.pixels().collect::<Vec<_>>(), expected);
      }
    }

    let mut ultra_config = RenderConfig::new(NonZeroU32::MIN);
    ultra_config.max_iterations = 16;
    ultra_config.passes = PassMask::new(1 << 11);
    let ultra_pixels = render_complete_with_strategy(
      Size::new(2, 2),
      bounds,
      &ultra_config,
      RenderStrategy::Scanline,
    );
    assert_eq!(ultra_pixels.len(), 4);
    assert!(ultra_pixels.iter().all(|&pixel| pixel != 0));
  }

  #[test]
  fn test_cooperative_yield_resumes_all_strategies_to_exact_pixels() {
    let size = Size::new(20, 14);
    let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
    let mut config = RenderConfig::new(NonZeroU32::MIN);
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
        let control =
          Arc::new(TaskControl::new(work.count_remaining_samples(config.passes), false));
        let deadline = ticks.get() + 1;
        let task = RenderTask {
          config: config.clone(),
          work,
          cartesian_space,
          control: Arc::clone(&control),
        };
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

  #[test]
  fn test_cooperative_yield_makes_forward_progress_when_single_pixel_exceeds_slice() {
    // Every pixel near z_0 = 0 for Julia c = 1/4 + 1e-8 exceeds INTERRUPT_POLL_INTERVAL without
    // cycling.
    let size = Size::new(6, 4);
    let bounds = Rect::new(Point::new(-1.0e-6, -1.0e-6), Size::new(2.0e-6, 2.0e-6));
    let mut config = RenderConfig::new(NonZeroU32::MIN);
    config.fractal = Fractal::Julia { julia: Julia { c: Point::new(0.25 + 1.0e-8, 0.0) } };
    config.max_iterations = 5_000;
    config.passes = PassMask::new(1 << 5);
    let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
    let cartesian_space = CartesianSpace::new(size, bounds);
    let expired_clock = || u64::MAX;

    for strategy in [
      RenderStrategy::Scanline,
      RenderStrategy::FloodFillBreadthFirst,
      RenderStrategy::FloodFillDepthFirst,
      RenderStrategy::MarianiSilver,
    ] {
      let image = Arc::new(SafeImage::new(size));
      let mut work = RenderWork::new(image.as_view(), strategy, config.passes);
      let mut slices = 0_u32;

      loop {
        slices += 1;
        assert!(slices <= 64, "cooperative yield stalled for {strategy:?}");
        let control =
          Arc::new(TaskControl::new(work.count_remaining_samples(config.passes), false));
        let task = RenderTask {
          config: config.clone(),
          work,
          cartesian_space,
          control: Arc::clone(&control),
        };
        match task.run_with_budget(YieldBudget::new(0, &expired_clock)) {
          RenderResult::Complete => {
            assert_eq!(control.samples_remaining(), 0);
            break;
          }
          RenderResult::Yield { work: remaining } => work = *remaining,
          RenderResult::Split { .. } | RenderResult::Cancelled => {
            panic!("unexpected non-yield interrupt")
          }
        }
      }

      assert!(slices > 1, "expected multi-slice yielding for {strategy:?}");
      assert_eq!(image.pixels().collect::<Vec<_>>(), expected);
    }

    // 64x supersampling (factor = 8) with max_iterations <= 4096 exercises mid-supersample sub_y
    // yielding on pixel 1.
    let ss_size = Size::new(4, 2);
    let mut ss_config = RenderConfig::new(NonZeroU32::MIN);
    ss_config.max_iterations = 64;
    ss_config.passes = PassMask::new(1 << 8);
    let ss_expected =
      render_complete_with_strategy(ss_size, bounds, &ss_config, RenderStrategy::Scanline);
    let ss_space = CartesianSpace::new(ss_size, bounds);
    let ss_image = Arc::new(SafeImage::new(ss_size));
    let mut ss_work =
      RenderWork::new(ss_image.as_view(), RenderStrategy::Scanline, ss_config.passes);
    let ss_ticks = Cell::new(0_u64);
    let ss_clock = || {
      let next = ss_ticks.get() + 1;
      ss_ticks.set(next);
      next
    };
    let mut ss_slices = 0_u32;
    loop {
      ss_slices += 1;
      assert!(ss_slices <= 16, "supersample cooperative yield stalled");
      let control =
        Arc::new(TaskControl::new(ss_work.count_remaining_samples(ss_config.passes), false));
      // Pixel 0's record_samples observes tick 1 < 4; pixel 1's sub_y rows observe ticks 2, 3, 4
      // and yield at sub_y = 2.
      let deadline = ss_ticks.get() + 4;
      let task =
        RenderTask { config: ss_config.clone(), work: ss_work, cartesian_space: ss_space, control };
      match task.run_with_budget(YieldBudget::new(deadline, &ss_clock)) {
        RenderResult::Complete => break,
        RenderResult::Yield { work: remaining } => ss_work = *remaining,
        RenderResult::Split { .. } | RenderResult::Cancelled => {
          panic!("unexpected non-yield interrupt")
        }
      }
    }
    assert_eq!(ss_slices, 8);
    // 7 slices yield mid-supersample on pixel 1 (4 ticks each = 28) + final pixel's record_samples
    // (1 tick) = 29 ticks.
    assert_eq!(ss_ticks.get(), 29);
    assert_eq!(ss_image.pixels().collect::<Vec<_>>(), ss_expected);
  }
}
