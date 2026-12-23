use std::cell::Cell;
use std::num::NonZeroU32;
use std::sync::Arc;

use fractal_core::{CartesianSpace, Point, Rect, SafeImage, Size, TaskControl};
use fractal_engine::fractals::{Fractal, Julia};
use fractal_engine::render::{
  PassMask,
  RenderConfig,
  RenderResult,
  RenderStrategy,
  RenderTask,
  RenderWork,
  YieldBudget,
};
use proptest::prelude::*;

fn render_complete(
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

#[test]
fn deep_release_oracle_high_iteration_strategies_match_bit_exact() {
  let size = Size::new(64, 64);
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 25_000;
  // Verify 1x (4-wide SIMD scanline vs scalar-FMA flood-fill/mariani-silver) and 4x supersampling
  // separately.
  let pass_masks = [PassMask::try_new(1 << 5).unwrap(), PassMask::try_new(1 << 6).unwrap()];

  let scenes = [
    // Seahorse valley boundary + interior bulbs.
    (Fractal::Mandelbrot, Rect::new(Point::new(-0.752, 0.095), Size::new(0.015, 0.015))),
    // Elephant valley near cusp.
    (Fractal::Mandelbrot, Rect::new(Point::new(0.245, -0.01), Size::new(0.02, 0.02))),
    // Classic dendrite/spiral Julia set.
    (
      Fractal::Julia { julia: Julia { c: Point::new(-0.8, 0.156) } },
      Rect::new(Point::new(-1.5, -1.5), Size::new(3.0, 3.0)),
    ),
  ];

  for (fractal, bounds) in scenes {
    config.fractal = fractal;
    for passes in pass_masks {
      config.passes = passes;
      let scanline = render_complete(size, bounds, &config, RenderStrategy::Scanline);
      for strategy in [
        RenderStrategy::FloodFillBreadthFirst,
        RenderStrategy::FloodFillDepthFirst,
        RenderStrategy::MarianiSilver,
      ] {
        assert_eq!(render_complete(size, bounds, &config, strategy), scanline);
      }
    }
  }
}

#[test]
fn deep_release_oracle_known_mathematical_escape_and_period_points() {
  let max_iter = 50_000;
  let mandelbrot = Fractal::Mandelbrot;
  // Main cardioid, period-2 bulb, period-4 center, period-3 island, and pre-periodic point i.
  for trapped in [
    Point::new(0.0, 0.0),
    Point::new(-1.0, 0.0),
    Point::new(-1.310_702_641_336_832_8, 0.0),
    Point::new(-1.754_877_666_246_692_7, 0.0),
    Point::new(0.0, 1.0),
  ] {
    assert_eq!(mandelbrot.escape_time(trapped, max_iter, || false), Some(max_iter));
  }
  // `c = -2` has `|z_1|^2 == 4.0`, exiting immediately at iteration 1 under strict `x^2 + y^2 <
  // 4.0` bailout.
  assert_eq!(mandelbrot.escape_time(Point::new(-2.0, 0.0), max_iter, || false), Some(1));

  // Parabolic cusp approaches 1/4 + eps slowly: pi / sqrt(eps) iterations (~314,159 for 1e-10;
  // ~3,142 for 1e-6).
  let cusp = mandelbrot.escape_time(Point::new(0.25 + 1.0e-6, 0.0), max_iter, || false).unwrap();
  assert!((3_100..=3_200).contains(&cusp), "unexpected cusp escape count {cusp}");

  // Exact Julia origin alignment across 128x128 grid samples.
  let space = CartesianSpace::new(
    Size::new(128, 128),
    Rect::new(Point::new(-2.0, -1.5), Size::new(3.0, 3.0)),
  );
  for y in 0..128 {
    let cy = space.transform_y(f64::from(y) + 0.5);
    for x in 0..128 {
      let cx = space.transform_x(f64::from(x) + 0.5);
      let c = Point::new(cx, cy);
      let m = mandelbrot.escape_time(c, 2_000, || false);
      let j =
        Fractal::Julia { julia: Julia { c } }.escape_time(Point::new(0.0, 0.0), 2_000, || false);
      assert_eq!(m, j);
    }
  }
}

fn render_via_cooperative_yields(
  size: Size<u32>,
  bounds: Rect<f64>,
  config: &RenderConfig,
  strategy: RenderStrategy,
) -> Vec<u32> {
  let image = Arc::new(SafeImage::new(size));
  let cartesian_space = CartesianSpace::new(size, bounds);
  let mut work = RenderWork::new(image.as_view(), strategy, config.passes);
  let mut task_config = config.clone();
  task_config.strategy = strategy;

  let mut previous_remaining = work.count_remaining_samples(config.passes);
  assert!(previous_remaining > 0);

  let ticks = Cell::new(0_u64);
  let expired_clock = || {
    let next = ticks.get() + 1;
    ticks.set(next);
    next
  };

  loop {
    let control = Arc::new(TaskControl::new(previous_remaining, work.current_pass(), false));
    let result = RenderTask {
      config: task_config.clone(),
      work,
      cartesian_space,
      control: Arc::clone(&control),
    }
    .run_with_budget(YieldBudget::new(1, &expired_clock));
    match result {
      RenderResult::Complete => {
        assert_eq!(control.samples_remaining(), 0);
        return image.pixels().collect();
      }
      RenderResult::Yield { work: next_work } => {
        let next_remaining = next_work.count_remaining_samples(config.passes);
        assert!(
          next_remaining < previous_remaining,
          "cooperative yield must decrease remaining work strictly monotonically ({next_remaining} < {previous_remaining})"
        );
        previous_remaining = next_remaining;
        work = *next_work;
      }
      RenderResult::Cancelled | RenderResult::Split { .. } => {
        panic!("unexpected outcome during non-split cooperative yield oracle: {result:?}");
      }
    }
  }
}

fn perimeter_8_connected_escape_mask(size: Size<u32>, scanline: &[u32]) -> Vec<bool> {
  let w = usize::try_from(size.width).expect("width fits in usize");
  let h = usize::try_from(size.height).expect("height fits in usize");
  let black = fractal_core::Rgb::BLACK.to_u32();
  let mut visited = vec![false; w * h];
  let mut queue = std::collections::VecDeque::new();
  for y in 0..h {
    for x in 0..w {
      if x == 0 || x + 1 == w || y == 0 || y + 1 == h {
        let index = y * w + x;
        visited[index] = true;
        if scanline[index] != black {
          queue.push_back((x, y));
        }
      }
    }
  }
  while let Some((x, y)) = queue.pop_front() {
    for dy in -1_isize..=1 {
      for dx in -1_isize..=1 {
        if dx == 0 && dy == 0 {
          continue;
        }
        let nx = x.checked_add_signed(dx);
        let ny = y.checked_add_signed(dy);
        if let (Some(nx), Some(ny)) = (nx, ny)
          && nx < w
          && ny < h
        {
          let next_index = ny * w + nx;
          if !visited[next_index] {
            visited[next_index] = true;
            if scanline[next_index] != black {
              queue.push_back((nx, ny));
            }
          }
        }
      }
    }
  }
  visited
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(48))]

  #[test]
  fn deep_release_prop_all_strategies_match_scanline_and_discrete_jordan_oracle(
    width in 16_u32..=40,
    height in 16_u32..=40,
    origin_x in -1.8_f64..=0.4,
    origin_y in -1.2_f64..=0.4,
    extent in 0.05_f64..=2.5,
    max_iterations in 16_u32..=256,
    use_julia in any::<bool>(),
    julia_cx in -1.2_f64..=0.6,
    julia_cy in -0.8_f64..=0.8,
    supersample in any::<bool>(),
  ) {
    let size = Size::new(width, height);
    let bounds = Rect::new(Point::new(origin_x, origin_y), Size::new(extent, extent));
    let mut config = RenderConfig::new(NonZeroU32::MIN);
    config.max_iterations = max_iterations;
    config.fractal = if use_julia {
      Fractal::Julia { julia: Julia { c: Point::new(julia_cx, julia_cy) } }
    } else {
      Fractal::Mandelbrot
    };
    config.passes = PassMask::try_new(if supersample { 1 << 6 } else { 1 << 5 }).unwrap();

    let black = fractal_core::Rgb::BLACK.to_u32();
    let scanline = render_complete(size, bounds, &config, RenderStrategy::Scanline);
    let bfs = render_complete(size, bounds, &config, RenderStrategy::FloodFillBreadthFirst);
    let dfs = render_complete(size, bounds, &config, RenderStrategy::FloodFillDepthFirst);
    let ms = render_complete(size, bounds, &config, RenderStrategy::MarianiSilver);

    // BFS and DFS traverse the exact same 8-connected exterior component, so they must match
    // bit-for-bit on every pixel.
    prop_assert_eq!(&bfs, &dfs);

    // Every pixel reachable from the perimeter via escaping cells must match Scanline bit-exact
    // (unvisited interior pockets enclosed by sub-grid-pinched trapped rings fill as BLACK per
    // math_01#holomorphic-open-mapping-interior-skipping).
    let expected_visited = perimeter_8_connected_escape_mask(size, &scanline);
    for (index, ((&scan_px, &bfs_px), &ms_px)) in
      scanline.iter().zip(bfs.iter()).zip(ms.iter()).enumerate()
    {
      let expected_bfs = if expected_visited[index] { scan_px } else { black };
      prop_assert_eq!(bfs_px, expected_bfs);
      if scan_px == black {
        prop_assert_eq!(ms_px, black);
      } else if ms_px != black {
        prop_assert_eq!(ms_px, scan_px);
      }
    }
  }

  #[test]
  fn deep_release_prop_cooperative_yield_makes_strict_progress_and_preserves_strategy_output(
    width in 6_u32..=16,
    height in 6_u32..=16,
    origin_x in -1.8_f64..=0.3,
    origin_y in -1.0_f64..=0.3,
    extent in 0.2_f64..=2.0,
    strategy_index in 0_usize..4,
  ) {
    let strategies = [
      RenderStrategy::Scanline,
      RenderStrategy::FloodFillBreadthFirst,
      RenderStrategy::FloodFillDepthFirst,
      RenderStrategy::MarianiSilver,
    ];
    let strategy = strategies[strategy_index];
    let size = Size::new(width, height);
    let bounds = Rect::new(Point::new(origin_x, origin_y), Size::new(extent, extent));
    let mut config = RenderConfig::new(NonZeroU32::MIN);
    config.max_iterations = 64;
    config.passes = PassMask::try_new(1 << 5).unwrap();

    let expected = render_complete(size, bounds, &config, strategy);
    let yielded = render_via_cooperative_yields(size, bounds, &config, strategy);
    prop_assert_eq!(yielded, expected);
  }
}
