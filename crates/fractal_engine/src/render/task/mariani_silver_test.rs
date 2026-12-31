use std::cell::Cell;
use std::num::NonZeroU32;
use std::sync::Arc;

use fractal_core::{CartesianSpace, Rgb, SafeImage, TaskControl};

use super::super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;
use crate::render::config::RenderConfig;
use crate::render::pass::PASSES;
use crate::render::task::context::{TaskMode, YieldBudget};

fn mariani_silver_complete(size: Size<u32>, bounds: Rect<f64>, config: &RenderConfig) -> Vec<u32> {
  let image = Arc::new(SafeImage::new(size));
  let space = CartesianSpace::new(size, bounds);
  let work = MarianiSilverWork::new(image.as_view(), config.passes.first_pass());
  let control = TaskControl::new(work.count_remaining_samples(config.passes), 0, false);
  let context = TaskContext::new(config, space, &control, TaskMode::Unbounded);
  assert!(matches!(work.run(&context), StepOutcome::Complete));
  drop(context);
  assert_eq!(control.samples_remaining(), 0);
  image.pixels().collect()
}

#[test]
fn mariani_silver_fills_trapped_cardioid_interior_and_subdivides_escaping_boundaries() {
  let size = Size::new(16, 16);
  let cardioid_bounds = Rect::new(Point::new(-0.2, -0.2), Size::new(0.3, 0.3));
  let space = CartesianSpace::new(size, cardioid_bounds);
  let pass_1x = pass_mask(1, 1);
  let p1x = pass_1x.first_pass();
  let p1x_u8 = u8::try_from(p1x).unwrap();
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 64;
  config.passes = pass_1x;

  let image = Arc::new(SafeImage::new(size));
  let view = image.as_view();
  let control = TaskControl::new(256, p1x_u8, false);
  {
    let context = TaskContext::new(&config, space, &control, TaskMode::Unbounded);
    let sampler = PassSampler::new(&context, &view, p1x, PASSES[p1x]);
    let mut state = MarianiSilverState::new(size);
    let root = state.rectangles.pop().unwrap();
    state.process_rect(&sampler, root).unwrap();
    // Entire 16x16 border is trapped, so zero child subdivisions are queued and all cells finish.
    assert_eq!(state.rectangles, []);
    assert_eq!(state.pending_cells(), 0);
  }
  assert_eq!(control.samples_remaining(), 0);
  assert!(image.pixels().all(|px| px == Rgb::BLACK.to_u32()));

  // Mixed boundary root rectangle subdivides into 4 child quadrants instead of filling interior.
  let mixed_size = Size::new(18, 14);
  let mixed_bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
  let mixed_space = CartesianSpace::new(mixed_size, mixed_bounds);
  let mixed_probe_image = Arc::new(SafeImage::new(mixed_size));
  let mixed_probe_view = mixed_probe_image.as_view();
  let mixed_probe_control =
    TaskControl::new(u64::from(mixed_size.width * mixed_size.height), p1x_u8, false);
  {
    let context = TaskContext::new(&config, mixed_space, &mixed_probe_control, TaskMode::Unbounded);
    let sampler = PassSampler::new(&context, &mixed_probe_view, p1x, PASSES[p1x]);
    let mut state = MarianiSilverState::new(mixed_size);
    let root = state.rectangles.pop().unwrap();
    state.process_rect(&sampler, root).unwrap();
    assert_eq!(state.rectangles.len(), 4);
    assert!(state.pending_cells() > 0);
  }

  config.passes = union_masks(pass_mask(4, 1), pass_1x);
  let completed = mariani_silver_complete(mixed_size, mixed_bounds, &config);
  assert!(completed.contains(&Rgb::BLACK.to_u32()));
  assert!(completed.iter().any(|&px| px != 0 && px != Rgb::BLACK.to_u32()));
}

#[test]
fn mariani_silver_handles_cancel_split_and_yield_resumption() {
  let size = Size::new(16, 12);
  let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
  let space = CartesianSpace::new(size, bounds);
  let pass_1x = pass_mask(1, 1);
  let p1x = pass_1x.first_pass();
  let p1x_u8 = u8::try_from(p1x).unwrap();
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 48;
  config.passes = pass_1x;
  let expected = mariani_silver_complete(size, bounds, &config);

  // Cancel aborts cleanly.
  let cancel_image = Arc::new(SafeImage::new(size));
  let cancel_control = TaskControl::new(192, p1x_u8, false);
  cancel_control.request_cancel();
  let cancel_context = TaskContext::new(&config, space, &cancel_control, TaskMode::Unbounded);
  assert!(matches!(
    MarianiSilverWork::new(cancel_image.as_view(), p1x).run(&cancel_context),
    StepOutcome::Cancelled
  ));

  // Split after yielding mid-pass preserves remaining rectangles and completes both halves
  // bit-exactly.
  let split_image = Arc::new(SafeImage::new(size));
  let seed_ticks = Cell::new(0_u64);
  let seed_clock = || {
    let next = seed_ticks.get() + 1;
    seed_ticks.set(next);
    next
  };
  let seed_work = MarianiSilverWork::new(split_image.as_view(), p1x);
  let seed_control =
    TaskControl::new(seed_work.count_remaining_samples(config.passes), p1x_u8, false);
  let seed_context = TaskContext::new(
    &config,
    space,
    &seed_control,
    TaskMode::Cooperative { budget: YieldBudget::new(1, &seed_clock) },
  );
  let StepOutcome::Yield { work: seeded } = seed_work.run(&seed_context) else {
    panic!("expected cooperative yield while seeding split state");
  };

  let split_control = TaskControl::new(seeded.count_remaining_samples(config.passes), p1x_u8, true);
  split_control.request_split();
  let split_context = TaskContext::new(&config, space, &split_control, TaskMode::Unbounded);
  let StepOutcome::Split { left, right } = seeded.run(&split_context) else {
    panic!("expected split outcome");
  };
  let right = right.unwrap();
  for part in [left, right] {
    let part_control = TaskControl::new(part.count_remaining_samples(config.passes), p1x_u8, false);
    let part_context = TaskContext::new(&config, space, &part_control, TaskMode::Unbounded);
    assert!(matches!(part.run(&part_context), StepOutcome::Complete));
  }
  assert_eq!(split_image.pixels().collect::<Vec<_>>(), expected);

  // Yield saves remaining rectangles and resumes to exact completion.
  let yield_image = Arc::new(SafeImage::new(size));
  let mut work = MarianiSilverWork::new(yield_image.as_view(), p1x);
  let initial_remaining = work.count_remaining_samples(config.passes);
  let ticks = Cell::new(0_u64);
  let clock = || {
    let next = ticks.get() + 1;
    ticks.set(next);
    next
  };
  let yield_control = TaskControl::new(initial_remaining, p1x_u8, false);
  let yield_context = TaskContext::new(
    &config,
    space,
    &yield_control,
    TaskMode::Cooperative { budget: YieldBudget::new(1, &clock) },
  );
  let StepOutcome::Yield { work: yielded } = work.run(&yield_context) else {
    panic!("expected cooperative yield");
  };
  assert!(yielded.count_remaining_samples(config.passes) < initial_remaining);
  work = yielded;

  let finish_control = TaskControl::new(work.count_remaining_samples(config.passes), p1x_u8, false);
  let finish_context = TaskContext::new(&config, space, &finish_control, TaskMode::Unbounded);
  assert!(matches!(work.run(&finish_context), StepOutcome::Complete));
  assert_eq!(yield_image.pixels().collect::<Vec<_>>(), expected);
}

#[test]
fn subdivide_splits_rectangle_into_balanced_quadrants() {
  let mut state =
    MarianiSilverState { cells: PackedCellGrid::new(Size::new(8, 6)), rectangles: Vec::new() };
  state.subdivide(Rect::new(Point::new(0, 0), Size::new(8, 6)));
  assert_eq!(
    state.rectangles,
    vec![
      Rect::new(Point::new(4, 3), Size::new(4, 3)),
      Rect::new(Point::new(0, 3), Size::new(4, 3)),
      Rect::new(Point::new(4, 0), Size::new(4, 3)),
      Rect::new(Point::new(0, 0), Size::new(4, 3)),
    ]
  );
}
