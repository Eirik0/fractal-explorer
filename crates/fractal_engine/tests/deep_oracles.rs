#![forbid(unsafe_code)]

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
};

fn render_complete(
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

#[test]
fn test_deep_release_oracle_high_iteration_strategies_match_bit_exact() {
  let size = Size::new(64, 64);
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 25_000;
  // Verify 1x (4-wide SIMD scanline vs scalar-FMA flood-fill/mariani-silver) and 4x supersampling
  // separately.
  let pass_masks = [
    PassMask::try_new(1 << 5).expect("valid 1x pass mask"),
    PassMask::try_new(1 << 6).expect("valid 4x pass mask"),
  ];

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
fn test_deep_release_oracle_known_mathematical_escape_and_period_points() {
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
  let cusp =
    mandelbrot.escape_time(Point::new(0.25 + 1.0e-6, 0.0), max_iter, || false).expect("complete");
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
