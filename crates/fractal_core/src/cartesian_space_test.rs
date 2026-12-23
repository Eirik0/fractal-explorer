use proptest::prelude::*;

use super::*;

#[test]
fn size_area_does_not_overflow_u32() {
  let size = Size::new(65_536, 65_537);
  assert_eq!(size.area(), 4_295_032_832);
}

#[test]
#[should_panic(expected = "image dimensions must be non-zero")]
fn zero_image_size_panics_at_construction() {
  std::hint::black_box(CartesianSpace::new(
    Size::new(0, 600),
    Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)),
  ));
}

#[test]
fn extreme_zoom_clamps_without_inverting() {
  let mut space = CartesianSpace::new(
    Size::new(800, 600),
    Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)),
  );

  space.zoom(Point::new(400.0, 300.0), 1.0);
  assert!(space.is_valid());

  space.zoom(Point::new(400.0, 300.0), 5.0);
  assert!(space.is_valid());

  space.zoom(Point::new(400.0, 300.0), -5.0);
  assert!(space.is_valid());
}

#[test]
fn zoom_is_exponential_and_reversible() {
  let initial = CartesianSpace::new(
    Size::new(800, 600),
    Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)),
  );
  let mut space = initial;
  let anchor = Point::new(250.0, 175.0);

  space.zoom(anchor, 0.5);
  space.zoom(anchor, -0.5);
  assert!((space.scale_inv - initial.scale_inv).abs() < 1e-15);
  assert!((space.origin.x - initial.origin.x).abs() < 1e-13);
  assert!((space.origin.y - initial.origin.y).abs() < 1e-13);

  space.zoom(anchor, 0.25);
  space.zoom(anchor, 0.25);
  let mut single_step = initial;
  single_step.zoom(anchor, 0.5);
  assert!((space.scale_inv - single_step.scale_inv).abs() < 1e-15);

  // Factors beyond 0.5 decompose into <= 0.5 steps and clamp cleanly at +-4.0.
  let mut pinch = initial;
  let anchor_re = pinch.transform_x(anchor.x);
  let anchor_im = pinch.transform_y(anchor.y);
  pinch.zoom(anchor, std::f64::consts::LN_2);
  assert!((pinch.scale_inv - initial.scale_inv * 0.5).abs() < 1e-15);
  assert!((pinch.transform_x(anchor.x) - anchor_re).abs() < 1e-12);
  assert!((pinch.transform_y(anchor.y) - anchor_im).abs() < 1e-12);
  pinch.zoom(anchor, -std::f64::consts::LN_2);
  assert!((pinch.scale_inv - initial.scale_inv).abs() < 1e-15);

  let mut capped = initial;
  capped.zoom(anchor, 10.0);
  let mut exact_cap = initial;
  exact_cap.zoom(anchor, 4.0);
  assert_eq!(capped, exact_cap);
  let mut capped_out = initial;
  capped_out.zoom(anchor, -10.0);
  let mut exact_cap_out = initial;
  exact_cap_out.zoom(anchor, -4.0);
  assert_eq!(capped_out, exact_cap_out);
}

#[test]
fn deep_zoom_per_pixel_ulp_floor_resize_and_zoom_out_recovery() {
  let mut space = CartesianSpace::new(
    Size::new(1_920, 1_080),
    Rect::new(Point::new(-0.85, 0.0), Size::new(0.2, 0.2)),
  );

  for _ in 0..80 {
    space.zoom(Point::new(960.0, 540.0), 0.5);
  }
  assert!(space.is_valid());
  for px in 0..1_920 {
    assert!(space.transform_x(f64::from(px)) < space.transform_x(f64::from(px + 1)));
  }

  let saturated = space;
  space.zoom(Point::new(960.0, 540.0), 0.5);
  assert_eq!(space, saturated);

  space.set_image_size(Size::new(3_840, 2_160));
  assert!(space.is_valid());
  for px in 0..16 {
    assert!(space.transform_x(f64::from(px)) < space.transform_x(f64::from(px + 1)));
  }

  let width_at_floor = space.transform_x(3_840.0) - space.transform_x(0.0);
  space.zoom(Point::new(1_920.0, 1_080.0), -0.5);
  assert!(space.transform_x(3_840.0) - space.transform_x(0.0) > width_at_floor);
}

#[test]
fn origin_deep_zoom_and_extreme_zoom_out_preserve_valid_bounds() {
  let mut origin_space = CartesianSpace::new(
    Size::new(800, 600),
    Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)),
  );
  for _ in 0..1_600 {
    origin_space.zoom(Point::new(400.0, 300.0), 0.5);
  }
  assert!(origin_space.is_valid());
  assert!(origin_space.scale_inv >= f64::MIN_POSITIVE);

  origin_space.set_image_size(Size::new(3_840, 2_160));
  assert!(origin_space.is_valid());
  assert!(origin_space.scale_inv >= f64::MIN_POSITIVE);

  let mut zoom_out = CartesianSpace::new(
    Size::new(800, 600),
    Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)),
  );
  for _ in 0..1_600 {
    zoom_out.zoom(Point::new(400.0, 300.0), -0.5);
  }
  assert!(zoom_out.is_valid());
  let saturated_out = zoom_out;
  zoom_out.zoom(Point::new(400.0, 300.0), -0.5);
  assert_eq!(zoom_out, saturated_out);

  zoom_out.set_image_size(Size::new(64, 64));
  assert!(zoom_out.is_valid());

  // Near f64::MAX (both positive and negative quadrants) where `max_scale < min_scale` on growth,
  // resize clamps center inward while preserving quadrant signs instead of overflowing.
  let near_max_scale = (f64::MAX * MIN_PIXEL_RELATIVE_STEP) * 2.0;
  let near_max_coord = f64::MAX - 8.0 * near_max_scale;
  let mut near_max = CartesianSpace::from_center_and_scale(
    Size::new(8, 8),
    Point::new(near_max_coord, near_max_coord),
    near_max_scale,
  );
  assert!(near_max.is_valid());
  near_max.set_image_size(Size::new(3_840, 2_160));
  assert!(near_max.is_valid());
  assert!(near_max.transform_x(1_920.0) > 0.0);
  assert!(near_max.transform_y(1_080.0) > 0.0);

  let mut near_min = CartesianSpace::from_center_and_scale(
    Size::new(8, 8),
    Point::new(-near_max_coord, -near_max_coord),
    near_max_scale,
  );
  assert!(near_min.is_valid());
  near_min.set_image_size(Size::new(3_840, 2_160));
  assert!(near_min.is_valid());
  assert!(near_min.transform_x(1_920.0) < 0.0);
  assert!(near_min.transform_y(1_080.0) < 0.0);
}

#[test]
fn is_valid_rejects_any_single_non_finite_endpoint() {
  let bad_origin_x = CartesianSpace {
    image_size: Size::new(4, 4),
    origin: Point::new(f64::NAN, 0.0),
    scale_inv: 1.0,
  };
  assert!(!bad_origin_x.is_valid());

  let bad_origin_y = CartesianSpace {
    image_size: Size::new(4, 4),
    origin: Point::new(0.0, f64::NAN),
    scale_inv: 1.0,
  };
  assert!(!bad_origin_y.is_valid());

  let bad_end_x = CartesianSpace {
    image_size: Size::new(4, 1),
    origin: Point::new(f64::MAX * 0.75, 0.0),
    scale_inv: f64::MAX * 0.25,
  };
  assert!(bad_end_x.origin.x.is_finite());
  assert!(bad_end_x.origin.y.is_finite());
  assert!(bad_end_x.transform_y(1.0).is_finite());
  assert!(!bad_end_x.transform_x(4.0).is_finite());
  assert!(!bad_end_x.is_valid());

  let bad_end_y = CartesianSpace {
    image_size: Size::new(1, 4),
    origin: Point::new(0.0, -f64::MAX * 0.75),
    scale_inv: f64::MAX * 0.25,
  };
  assert!(bad_end_y.origin.x.is_finite());
  assert!(bad_end_y.origin.y.is_finite());
  assert!(bad_end_y.transform_x(1.0).is_finite());
  assert!(!bad_end_y.transform_y(4.0).is_finite());
  assert!(!bad_end_y.is_valid());
}

#[test]
fn upward_imaginary_axis_and_zoom_anchor_invariance() {
  let initial_bounds = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
  let mut space = CartesianSpace::new(Size::new(800, 600), initial_bounds);
  assert!((space.transform_y(0.0) - 2.0).abs() < 1e-12);
  assert!((space.transform_y(300.0)).abs() < 1e-12);
  assert!((space.transform_y(600.0) + 2.0).abs() < 1e-12);
  assert!(space.transform_y(0.0) > space.transform_y(600.0));

  let anchor = Point::new(250.0, 175.0);
  let anchor_re = space.transform_x(anchor.x);
  let anchor_im = space.transform_y(anchor.y);

  space.zoom(anchor, 0.4);
  assert!((space.transform_x(anchor.x) - anchor_re).abs() < 1e-12);
  assert!((space.transform_y(anchor.y) - anchor_im).abs() < 1e-12);

  space.zoom(anchor, -0.3);
  assert!((space.transform_x(anchor.x) - anchor_re).abs() < 1e-12);
  assert!((space.transform_y(anchor.y) - anchor_im).abs() < 1e-12);
}

#[test]
fn translate_and_set_bounds_round_trip() {
  let initial_bounds = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
  let initial = CartesianSpace::new(Size::new(800, 600), initial_bounds);
  let mut moved = initial;

  moved.translate(Point::new(100.0, -50.0));
  assert!(moved.transform_x(0.0) > initial.transform_x(0.0));
  assert!(moved.transform_y(0.0) > initial.transform_y(0.0));
  assert!((moved.transform_y(50.0) - initial.transform_y(0.0)).abs() < 1e-12);

  moved.set_bounds(initial_bounds);
  assert_eq!(moved, initial);
  let pose = moved.pose();
  assert_eq!(pose.origin.x.to_bits(), moved.transform_x(0.0).to_bits());
  assert_eq!(pose.origin.y.to_bits(), moved.transform_y(0.0).to_bits());
  assert!(pose.scale_inv > 0.0);
}

#[test]
fn resize_round_trip_preserves_center_area_and_bounds() {
  let initial_bounds = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
  let mut space = CartesianSpace::new(Size::new(800, 600), initial_bounds);
  let initial_left = space.transform_x(0.0);
  let initial_right = space.transform_x(800.0);
  let initial_top = space.transform_y(0.0);
  let initial_bottom = space.transform_y(600.0);
  assert!(initial_top > initial_bottom);
  let initial_area = (initial_right - initial_left) * (initial_top - initial_bottom);

  space.set_image_size(Size::new(300, 900));
  let portrait_area = (space.transform_x(300.0) - space.transform_x(0.0))
    * (space.transform_y(0.0) - space.transform_y(900.0));
  assert!((portrait_area - initial_area).abs() < 1e-12);
  assert!(space.transform_x(150.0).abs() < 1e-12);
  assert!(space.transform_y(450.0).abs() < 1e-12);

  space.set_image_size(Size::new(800, 600));
  assert!((space.transform_x(0.0) - initial_left).abs() < 1e-12);
  assert!((space.transform_x(800.0) - initial_right).abs() < 1e-12);
  assert!((space.transform_y(0.0) - initial_top).abs() < 1e-12);
  assert!((space.transform_y(600.0) - initial_bottom).abs() < 1e-12);
}

#[test]
fn translate_across_exponent_boundary_preserves_precision_and_zoom_out() {
  let scale_inv = 0.25 * MIN_PIXEL_RELATIVE_STEP;
  let mut space = CartesianSpace {
    image_size: Size::new(3, 3),
    origin: Point::new(0.25 - 3.0 * scale_inv, 0.0),
    scale_inv,
  };
  assert!(space.is_valid());

  let before_pan = space;
  space.translate(Point::new(4.0, 0.0));
  assert_eq!(space, before_pan);
  assert!(space.is_valid());

  space.zoom(Point::new(1.5, 1.5), -0.1);
  assert!(space.scale_inv > scale_inv);
  assert!(space.is_valid());
}

#[test]
fn extreme_aspect_resize_near_f64_max_clamps_to_exact_max_scale() {
  let center = Point::new(2.0_f64.powi(1022), 0.0);
  let initial_scale = 2.0_f64.powi(1013);
  let mut space = CartesianSpace::from_center_and_scale(Size::new(256, 256), center, initial_scale);
  assert!(space.is_valid());

  space.set_image_size(Size::new(1_024, 4));
  assert!(space.is_valid());
  let expected_max_scale = ((f64::MAX - center.x) * 0.5) / 1_024.0;
  assert_eq!(space.scale_inv.to_bits(), expected_max_scale.to_bits());
  assert!(ulp_distance(space.transform_x(512.0), center.x) <= 1);
}

fn ulp_distance(a: f64, b: f64) -> u64 {
  assert!(a.is_finite());
  assert!(b.is_finite());
  let to_ordered = |v: f64| -> u64 {
    let bits = v.to_bits();
    if bits >> 63 == 0 { bits ^ (1_u64 << 63) } else { !bits }
  };
  to_ordered(a).abs_diff(to_ordered(b))
}

#[derive(Clone, Copy, Debug)]
enum ViewportOp {
  Pan { dx: f64, dy: f64 },
  Resize { width: u32, height: u32 },
  Zoom { factor: f64, ux: f64, uy: f64 },
}

fn viewport_op_strategy() -> impl Strategy<Value = ViewportOp> {
  prop_oneof![
    (-500.0_f64..=500.0, -500.0_f64..=500.0).prop_map(|(dx, dy)| ViewportOp::Pan { dx, dy }),
    (2_u32..=2_048, 2_u32..=2_048).prop_map(|(width, height)| ViewportOp::Resize { width, height }),
    (0.0_f64..=1.0, 0.0_f64..=1.0, -0.5_f64..=0.5).prop_map(|(ux, uy, factor)| ViewportOp::Zoom {
      factor,
      ux,
      uy
    }),
  ]
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_ulp_floor_keeps_adjacent_pixels_strictly_monotonic(
    width in 2_u32..=4_096,
    height in 2_u32..=4_096,
    origin_x in -1.0e4_f64..=1.0e4,
    origin_y in -1.0e4_f64..=1.0e4,
    extent_w in 1.0e-4_f64..=1.0e4,
    extent_h in 1.0e-4_f64..=1.0e4,
  ) {
    let mut space = CartesianSpace::new(
      Size::new(width, height),
      Rect::new(Point::new(origin_x, origin_y), Size::new(extent_w, extent_h)),
    );
    for zoom_step in [0.0, 40.0] {
      if zoom_step > 0.0 {
        space.zoom(Point::new(f64::from(width) * 0.5, f64::from(height) * 0.5), zoom_step);
      }
      prop_assert!(space.is_valid());
      prop_assert!(space.scale_inv >= f64::MIN_POSITIVE);
      for px in [0, width / 2, width - 2] {
        prop_assert!(space.transform_x(f64::from(px)) < space.transform_x(f64::from(px + 1)));
      }
      for py in [0, height / 2, height - 2] {
        prop_assert!(space.transform_y(f64::from(py)) > space.transform_y(f64::from(py + 1)));
      }
    }
  }

  #[test]
  fn prop_exponential_zoom_preserves_anchor_and_reverses_within_four_ulps(
    width in 4_u32..=2_048,
    height in 4_u32..=2_048,
    origin_x in -100.0_f64..=100.0,
    origin_y in -100.0_f64..=100.0,
    extent in 1.0e-4_f64..=100.0,
    ux in 0.0_f64..=1.0,
    uy in 0.0_f64..=1.0,
    factor in -0.5_f64..=0.5,
  ) {
    let initial = CartesianSpace::new(
      Size::new(width, height),
      Rect::new(Point::new(origin_x, origin_y), Size::new(extent, extent)),
    );
    let anchor = Point::new(ux * f64::from(width), uy * f64::from(height));
    let before_x = initial.transform_x(anchor.x);
    let before_y = initial.transform_y(anchor.y);

    let mut zoomed = initial;
    zoomed.zoom(anchor, factor);
    prop_assert!(zoomed.is_valid());

    let mag_x = before_x
      .abs()
      .max(initial.origin.x.abs())
      .max(zoomed.origin.x.abs())
      .max((anchor.x * zoomed.scale_inv).abs())
      .max(1.0);
    let mag_y = before_y
      .abs()
      .max(initial.origin.y.abs())
      .max(zoomed.origin.y.abs())
      .max((anchor.y * zoomed.scale_inv).abs())
      .max(1.0);
    prop_assert!((zoomed.transform_x(anchor.x) - before_x).abs() <= 16.0 * f64::EPSILON * mag_x);
    prop_assert!((zoomed.transform_y(anchor.y) - before_y).abs() <= 16.0 * f64::EPSILON * mag_y);

    zoomed.zoom(anchor, -factor);
    prop_assert!(zoomed.is_valid());
    prop_assert!(ulp_distance(zoomed.scale_inv, initial.scale_inv) <= 4);
  }

  #[test]
  fn prop_stateful_viewport_traces_always_preserve_validity_and_monotonicity(
    ops in proptest::collection::vec(viewport_op_strategy(), 1..=12),
  ) {
    let mut space = CartesianSpace::new(
      Size::new(640, 480),
      Rect::new(Point::new(-2.0, -1.5), Size::new(3.0, 3.0)),
    );
    let mut current_size = Size::new(640, 480);

    for op in ops {
      match op {
        ViewportOp::Pan { dx, dy } => space.translate(Point::new(dx, dy)),
        ViewportOp::Resize { width, height } => {
          current_size = Size::new(width, height);
          space.set_image_size(current_size);
        }
        ViewportOp::Zoom { factor, ux, uy } => {
          space.zoom(
            Point::new(ux * f64::from(current_size.width), uy * f64::from(current_size.height)),
            factor,
          );
        }
      }
      prop_assert!(space.is_valid());
      prop_assert!(space.scale_inv >= f64::MIN_POSITIVE);
      prop_assert!(space.transform_x(0.0) < space.transform_x(1.0));
      prop_assert!(space.transform_y(0.0) > space.transform_y(1.0));
    }
  }
}
