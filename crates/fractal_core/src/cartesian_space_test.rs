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

  // Near f64::MAX where `max_scale < min_scale` on growth, resize clamps center inward instead of
  // overflowing.
  let near_max_scale = (f64::MAX * MIN_PIXEL_RELATIVE_STEP) * 2.0;
  let mut near_max = CartesianSpace::from_center_and_scale(
    Size::new(8, 8),
    Point::new(f64::MAX - 8.0 * near_max_scale, 0.0),
    near_max_scale,
  );
  assert!(near_max.is_valid());
  near_max.set_image_size(Size::new(3_840, 2_160));
  assert!(near_max.is_valid());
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
