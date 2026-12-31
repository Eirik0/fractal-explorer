use std::cell::Cell;
use std::collections::VecDeque;
use std::num::NonZeroU32;

use fractal_core::{ColorStep, Palette, Rect, Rgb, SafeImage, Size};

use super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;
use crate::fractals::{Fractal, Julia};

fn non_zero(value: u32) -> NonZeroU32 {
  NonZeroU32::new(value).unwrap()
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
  let control = Arc::new(TaskControl::new(
    work.count_remaining_samples(config.passes),
    work.current_pass(),
    size.area() > 1,
  ));
  let mut task_config = config.clone();
  task_config.strategy = strategy;

  let result =
    RenderTask { config: task_config, work, cartesian_space, control: Arc::clone(&control) }.run();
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
    let control = Arc::new(TaskControl::new(
      work.count_remaining_samples(config.passes),
      work.current_pass(),
      can_split,
    ));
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
fn flood_fill_and_mariani_silver_match_scanline_across_fractals_and_black_palette() {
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
fn flood_fill_mid_pass_splits_preserve_exact_pixels() {
  let mut config = RenderConfig::new(non_zero(4));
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
    let ticks = Cell::new(0_u64);
    let clock = || {
      let next = ticks.get() + 1;
      ticks.set(next);
      next
    };
    let initial_final = RenderWork(RenderWorkKind::FloodFill {
      work: FloodFillWork::new(final_image.as_view(), order, config.passes.last_pass()),
    });
    let seed_control = Arc::new(TaskControl::new(
      initial_final.count_remaining_samples(config.passes),
      initial_final.current_pass(),
      false,
    ));
    let seed_task = RenderTask {
      config: config.clone(),
      work: initial_final,
      cartesian_space,
      control: seed_control,
    };
    let RenderResult::Yield { work: seeded_final } =
      seed_task.run_with_budget(YieldBudget::new(45, &clock))
    else {
      panic!("expected mid-pass cooperative yield");
    };
    run_with_forced_splits(&config, cartesian_space, *seeded_final);
    assert_eq!(final_image.pixels().collect::<Vec<_>>(), expected);
  }
}

#[test]
fn mariani_silver_mid_pass_splits_and_final_pass_crop_preserve_exact_pixels() {
  let mut config = RenderConfig::new(non_zero(4));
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
  let ticks = Cell::new(0_u64);
  let clock = || {
    let next = ticks.get() + 1;
    ticks.set(next);
    next
  };
  let initial_final = RenderWork(RenderWorkKind::MarianiSilver {
    work: MarianiSilverWork::new(final_image.as_view(), config.passes.last_pass()),
  });
  let seed_control = Arc::new(TaskControl::new(
    initial_final.count_remaining_samples(config.passes),
    initial_final.current_pass(),
    false,
  ));
  let seed_task = RenderTask {
    config: config.clone(),
    work: initial_final,
    cartesian_space,
    control: seed_control,
  };
  let RenderResult::Yield { work: seeded_final } =
    seed_task.run_with_budget(YieldBudget::new(80, &clock))
  else {
    panic!("expected mid-pass cooperative yield");
  };
  run_with_forced_splits(&config, cartesian_space, *seeded_final);
  assert_eq!(final_image.pixels().collect::<Vec<_>>(), expected);
}

#[test]
fn custom_pass_masks_and_4096x_pass_match_scanline_under_splits() {
  let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));

  for (size, passes) in [
    (Size::new(132, 70), pass_mask(32, 1)),
    (Size::new(132, 70), union_masks(pass_mask(8, 1), pass_mask(1, 1))),
    (Size::new(16, 16), pass_mask(4, 1)),
    (Size::new(12, 10), pass_mask(1, 1)),
    (Size::new(12, 10), union_masks(pass_mask(8, 1), pass_mask(1, 2))),
  ] {
    let cartesian_space = CartesianSpace::new(size, bounds);
    let mut config = RenderConfig::new(non_zero(4));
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
  ultra_config.passes = pass_mask(1, 64);
  let ultra_pixels =
    render_complete_with_strategy(Size::new(2, 2), bounds, &ultra_config, RenderStrategy::Scanline);
  assert_eq!(ultra_pixels.len(), 4);
  assert!(ultra_pixels.iter().all(|&pixel| pixel != 0));
}

#[test]
fn cooperative_yield_resumes_all_strategies_to_exact_pixels() {
  let size = Size::new(20, 14);
  let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 48;
  config.passes = union_masks(union_masks(pass_mask(2, 1), pass_mask(1, 1)), pass_mask(1, 2));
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
      let control = Arc::new(TaskControl::new(
        work.count_remaining_samples(config.passes),
        work.current_pass(),
        false,
      ));
      let deadline = ticks.get() + 1;
      let task =
        RenderTask { config: config.clone(), work, cartesian_space, control: Arc::clone(&control) };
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
fn cooperative_yield_makes_forward_progress_when_single_pixel_exceeds_slice() {
  // Every pixel near z_0 = 0 for Julia c = 1/4 + 1e-8 exceeds INTERRUPT_POLL_INTERVAL without
  // cycling.
  let size = Size::new(6, 4);
  let bounds = Rect::new(Point::new(-1.0e-6, -1.0e-6), Size::new(2.0e-6, 2.0e-6));
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.fractal = Fractal::Julia { julia: Julia { c: Point::new(0.25 + 1.0e-8, 0.0) } };
  config.max_iterations = 5_000;
  config.passes = pass_mask(1, 1);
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
      let control = Arc::new(TaskControl::new(
        work.count_remaining_samples(config.passes),
        work.current_pass(),
        false,
      ));
      let task =
        RenderTask { config: config.clone(), work, cartesian_space, control: Arc::clone(&control) };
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
}

#[test]
fn cooperative_yield_resumes_mid_supersample_rows_cleanly() {
  // 64x supersampling (factor = 8) with max_iterations <= 4096 exercises mid-supersample sub_y
  // yielding on pixel 1.
  let bounds = Rect::new(Point::new(-1.0e-6, -1.0e-6), Size::new(2.0e-6, 2.0e-6));
  let supersample_size = Size::new(4, 2);
  let mut supersample_config = RenderConfig::new(NonZeroU32::MIN);
  supersample_config.max_iterations = 64;
  supersample_config.passes = pass_mask(1, 8);
  let supersample_expected = render_complete_with_strategy(
    supersample_size,
    bounds,
    &supersample_config,
    RenderStrategy::Scanline,
  );
  let supersample_space = CartesianSpace::new(supersample_size, bounds);
  let supersample_image = Arc::new(SafeImage::new(supersample_size));
  let mut supersample_work = RenderWork::new(
    supersample_image.as_view(),
    RenderStrategy::Scanline,
    supersample_config.passes,
  );
  let supersample_ticks = Cell::new(0_u64);
  let supersample_clock = || {
    let next = supersample_ticks.get() + 1;
    supersample_ticks.set(next);
    next
  };
  let mut supersample_slices = 0_u32;
  loop {
    supersample_slices += 1;
    assert!(supersample_slices <= 16, "supersample cooperative yield stalled");
    let control = Arc::new(TaskControl::new(
      supersample_work.count_remaining_samples(supersample_config.passes),
      supersample_work.current_pass(),
      false,
    ));
    // Pixel 0's record_samples observes tick 1 < 4; pixel 1's sub_y rows observe ticks 2, 3, 4
    // and yield at sub_y = 2.
    let deadline = supersample_ticks.get() + 4;
    let task = RenderTask {
      config: supersample_config.clone(),
      work: supersample_work,
      cartesian_space: supersample_space,
      control,
    };
    match task.run_with_budget(YieldBudget::new(deadline, &supersample_clock)) {
      RenderResult::Complete => break,
      RenderResult::Yield { work: remaining } => supersample_work = *remaining,
      RenderResult::Split { .. } | RenderResult::Cancelled => {
        panic!("unexpected non-yield interrupt")
      }
    }
  }
  assert_eq!(supersample_slices, 8);
  // 7 slices yield mid-supersample on pixel 1 (4 ticks each = 28) + final pixel's record_samples
  // (1 tick) = 29 ticks.
  assert_eq!(supersample_ticks.get(), 29);
  assert_eq!(supersample_image.pixels().collect::<Vec<_>>(), supersample_expected);
}
