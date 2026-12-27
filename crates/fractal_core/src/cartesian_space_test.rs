use proptest::prelude::*;

use super::*;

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
  capped.zoom(anchor, 25.0);
  let mut exact_cap = initial;
  exact_cap.zoom(anchor, 10.0);
  assert_eq!(capped, exact_cap);
  let mut capped_out = initial;
  capped_out.zoom(anchor, -25.0);
  let mut exact_cap_out = initial;
  exact_cap_out.zoom(anchor, -10.0);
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
  assert!((zoom_out.scale_inv * (800.0_f64 * 600.0_f64).sqrt()).is_finite());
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
  let base = CartesianSpace::from_center_and_scale(Size::new(4, 4), Point::new(0.0, 0.0), 1.0);
  assert!(!CartesianSpace { origin: Point::new(f64::NAN, 0.0), ..base }.is_valid());
  assert!(!CartesianSpace { origin: Point::new(0.0, f64::NAN), ..base }.is_valid());

  let bad_end_x = CartesianSpace {
    image_size: Size::new(4, 1),
    origin: Point::new(f64::MAX * 0.75, 0.0),
    scale_inv: f64::MAX * 0.25,
    rotation: 0.0,
    step_cos: f64::MAX * 0.25,
    step_sin: 0.0,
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
    rotation: 0.0,
    step_cos: f64::MAX * 0.25,
    step_sin: 0.0,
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
fn translate_and_from_view_round_trip() {
  let initial_view = ViewportView::new(Point::new(-0.6, 0.0), 3.1, 0.0);
  let initial = CartesianSpace::from_view(Size::new(800, 600), initial_view);
  let mut moved = initial;

  moved.translate(Point::new(100.0, -50.0));
  assert!(moved.transform_x(0.0) > initial.transform_x(0.0));
  assert!(moved.transform_y(0.0) > initial.transform_y(0.0));
  assert!((moved.transform_y(50.0) - initial.transform_y(0.0)).abs() < 1e-12);

  moved.set_view(initial_view);
  assert_eq!(moved, initial);
  let pose = moved.pose();
  assert!((pose.center.x - initial_view.center.x).abs() < 1e-12);
  assert!((pose.center.y - initial_view.center.y).abs() < 1e-12);
  assert_eq!(pose.center.x.to_bits(), moved.transform_x(400.0).to_bits());
  assert_eq!(pose.center.y.to_bits(), moved.transform_y(300.0).to_bits());
  assert_eq!(pose.rotation.to_bits(), 0.0_f64.to_bits());
  let expected_scale = initial_view.span / (800.0_f64 * 600.0_f64).sqrt();
  assert!((pose.scale_inv - expected_scale).abs() < 1e-15);
}

#[test]
fn from_view_rejects_invalid_dimensions_and_span() {
  let cases = [
    (Size::new(0, 600), 3.2),
    (Size::new(800, 0), 3.2),
    (Size::new(800, 600), 0.0),
    (Size::new(800, 600), f64::NAN),
  ];
  for (size, span) in cases {
    let view = ViewportView::new(Point::new(0.0, 0.0), span, 0.0);
    std::panic::catch_unwind(|| CartesianSpace::from_view(size, view)).unwrap_err();
  }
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
    rotation: 0.0,
    step_cos: scale_inv,
    step_sin: 0.0,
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

#[test]
fn rotation_transform_view_and_oblique_zoom_preserve_anchors() {
  let initial_bounds = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
  let mut space = CartesianSpace::new(Size::new(800, 600), initial_bounds);
  assert!(!space.is_rotated());
  assert_eq!(normalize_rotation(-0.0).to_bits(), 0.0_f64.to_bits());
  assert_eq!(normalize_rotation(std::f64::consts::TAU).to_bits(), 0.0_f64.to_bits());
  assert!((normalize_rotation(-std::f64::consts::PI) - std::f64::consts::PI).abs() < 1e-15);
  assert!((normalize_rotation(-0.5) + 0.5).abs() < 1e-15);
  assert!(
    (normalize_rotation(1.5 * std::f64::consts::PI) + std::f64::consts::FRAC_PI_2).abs() < 1e-15
  );

  // Single-axis X and Y pans through `transform_view` both translate accurately.
  let mut pan_x = space;
  pan_x.transform_view(ViewTransform { offset: Point::new(40.0, 0.0), ..ViewTransform::default() });
  assert_ne!(pan_x.origin.x, space.origin.x);
  assert_eq!(pan_x.origin.y, space.origin.y);
  let mut pan_y = space;
  pan_y.transform_view(ViewTransform { offset: Point::new(0.0, 30.0), ..ViewTransform::default() });
  assert_eq!(pan_y.origin.x, space.origin.x);
  assert_ne!(pan_y.origin.y, space.origin.y);

  // Non-finite zoom factor leaves state untouched without clamping Infinity to finite steps.
  let before_non_finite_zoom = space;
  space.zoom(Point::new(400.0, 300.0), f64::INFINITY);
  space.zoom(Point::new(400.0, 300.0), f64::NAN);
  assert_eq!(space, before_non_finite_zoom);

  // Oblique rotation (cos != 0, sin != 1) zoom preserves anchor and scales arbitrary pixel offsets.
  let mut oblique = space;
  oblique.rotate(Point::new(400.0, 300.0), 0.7);
  let oblique_anchor = Point::new(250.0, 175.0);
  let oblique_probe = Point::new(100.0, 50.0);
  let anchor_before_zoom = oblique.transform_point(oblique_anchor);
  let probe_before_zoom = oblique.transform_point(oblique_probe);
  oblique.zoom(oblique_anchor, std::f64::consts::LN_2);
  let anchor_after_zoom = oblique.transform_point(oblique_anchor);
  let probe_after_zoom = oblique.transform_point(oblique_probe);
  assert!((anchor_after_zoom.x - anchor_before_zoom.x).abs() < 1e-12);
  assert!((anchor_after_zoom.y - anchor_before_zoom.y).abs() < 1e-12);
  assert!(
    ((probe_after_zoom.x - anchor_before_zoom.x)
      - 0.5 * (probe_before_zoom.x - anchor_before_zoom.x))
      .abs()
      < 1e-12
  );
  assert!(
    ((probe_after_zoom.y - anchor_before_zoom.y)
      - 0.5 * (probe_before_zoom.y - anchor_before_zoom.y))
      .abs()
      < 1e-12
  );

  // Quarter-turn clockwise finger twist (+PI/2) and two-finger similarity transform preserve both
  // finger complex coordinates simultaneously.
  let anchor = Point::new(250.0, 175.0);
  let anchor_before = space.transform_point(anchor);
  space.rotate(anchor, std::f64::consts::FRAC_PI_2);
  assert!(space.is_rotated());
  let anchor_after = space.transform_point(anchor);
  assert!((anchor_after.x - anchor_before.x).abs() < 1e-12);
  assert!((anchor_after.y - anchor_before.y).abs() < 1e-12);

  let step_right = space.transform_point(Point::new(anchor.x + 10.0, anchor.y));
  let step_up = space.transform_point(Point::new(anchor.x, anchor.y - 10.0));
  assert!((step_right.x - anchor_after.x).abs() < 1e-12);
  assert!(step_right.y > anchor_after.y);
  assert!(step_up.x < anchor_after.x);
  assert!((step_up.y - anchor_after.y).abs() < 1e-12);

  let left_complex = space.transform_point(Point::new(200.0, 200.0));
  let right_complex = space.transform_point(Point::new(400.0, 200.0));
  let angle = std::f64::consts::FRAC_PI_6;
  let arm_horizontal = 200.0 * angle.cos();
  let arm_vertical = 200.0 * angle.sin();
  let left_end = Point::new(340.0 - arm_horizontal, 230.0 - arm_vertical);
  let right_end = Point::new(340.0 + arm_horizontal, 230.0 + arm_vertical);
  space.transform_view(ViewTransform {
    offset: Point::new(40.0, 30.0),
    anchor: Point::new(340.0, 230.0),
    log_scale: std::f64::consts::LN_2,
    delta_rotation: angle,
  });
  let after_left = space.transform_point(left_end);
  let after_right = space.transform_point(right_end);
  assert!((after_left.x - left_complex.x).abs() < 1e-11);
  assert!((after_left.y - left_complex.y).abs() < 1e-11);
  assert!((after_right.x - right_complex.x).abs() < 1e-11);
  assert!((after_right.y - right_complex.y).abs() < 1e-11);
}

#[test]
fn set_view_and_rotated_row_round_trip() {
  let initial_bounds = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
  let mut space = CartesianSpace::new(Size::new(800, 600), initial_bounds);
  space.transform_view(ViewTransform {
    offset: Point::new(40.0, 30.0),
    anchor: Point::new(340.0, 230.0),
    log_scale: std::f64::consts::LN_2,
    delta_rotation: std::f64::consts::FRAC_PI_3,
  });

  // Canonical `set_view` round-trips across aspect-ratio resizes using area-invariant span.
  let saved_pose = space.pose();
  let saved_span = saved_pose.scale_inv * (800.0_f64 * 600.0_f64).sqrt();
  let hoisted_row = space.rotated_row(175.5);
  let hoisted_point = hoisted_row.transform_x(250.25);
  let direct_point = space.transform_point(Point::new(250.25, 175.5));
  assert_eq!(hoisted_point.x.to_bits(), direct_point.x.to_bits());
  assert_eq!(hoisted_point.y.to_bits(), direct_point.y.to_bits());

  space.set_image_size(Size::new(360, 740));
  assert!(space.is_valid());
  let resized_span = space.pose().scale_inv * (360.0_f64 * 740.0_f64).sqrt();
  assert!((resized_span - saved_span).abs() < 1e-12);

  let mut restored = CartesianSpace::new(Size::new(360, 740), initial_bounds);
  restored.set_view(ViewportView::new(saved_pose.center, saved_span, saved_pose.rotation));
  assert!((restored.pose().center.x - saved_pose.center.x).abs() < 1e-12);
  assert!((restored.pose().center.y - saved_pose.center.y).abs() < 1e-12);
  assert!((restored.scale_inv - space.scale_inv).abs() < 1e-15);
  assert_eq!(restored.pose().rotation.to_bits(), saved_pose.rotation.to_bits());
  let restored_origin = restored.transform_point(Point::new(0.0, 0.0));
  let restored_right = restored.transform_point(Point::new(1.0, 0.0));
  assert!(
    (restored_right.x - restored_origin.x - restored.scale_inv * saved_pose.rotation.cos()).abs()
      < 1e-15
  );
  assert!(
    (restored_right.y - restored_origin.y - restored.scale_inv * saved_pose.rotation.sin()).abs()
      < 1e-15
  );

  let before_invalid = restored;
  for invalid_view in [
    ViewportView::new(Point::new(0.0, 0.0), 0.0, 0.5),
    ViewportView::new(Point::new(0.0, 0.0), -4.0, 0.5),
    ViewportView::new(Point::new(0.0, 0.0), f64::INFINITY, 0.5),
    ViewportView::new(Point::new(f64::NAN, 0.0), 1.0, 0.0),
    ViewportView::new(Point::new(0.0, f64::INFINITY), 1.0, 0.0),
    ViewportView::new(Point::new(0.0, 0.0), 1.0, f64::NAN),
    ViewportView::new(Point::new(f64::MAX, 0.0), 1.0, 0.0),
  ] {
    restored.set_view(invalid_view);
  }
  assert_eq!(restored, before_invalid);

  let mut tiny_view = CartesianSpace::new(Size::new(1, 1), initial_bounds);
  tiny_view.set_view(ViewportView::new(Point::new(0.0, 0.0), f64::MIN_POSITIVE, 0.0));
  assert_eq!(tiny_view.scale_inv, f64::MIN_POSITIVE);
}

#[test]
fn set_view_clamps_out_of_envelope_scale_for_representable_centers() {
  let initial_bounds = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
  // Cross-DPR deep-zoom pose valid at 800x600 clamps to precision floor at 3840x2160 while
  // preserving exact (center, rotation).
  let deep_center = Point::new(-0.75, 0.1);
  let mut high_dpi = CartesianSpace::new(Size::new(3_840, 2_160), initial_bounds);
  high_dpi.set_view(ViewportView::new(deep_center, 1.0e-300, 0.65));
  assert!(high_dpi.is_valid());
  assert!((high_dpi.pose().center.x - deep_center.x).abs() < 1e-12);
  assert!((high_dpi.pose().center.y - deep_center.y).abs() < 1e-12);
  assert_eq!(high_dpi.pose().rotation.to_bits(), 0.65_f64.to_bits());
  assert_ne!(high_dpi.transform_point(Point::new(1.0, 0.0)), high_dpi.origin);

  // Origin deep-zoom across rotated angles stays valid even when MIN_POSITIVE / cos rounds down.
  let mut origin_view = CartesianSpace::new(Size::new(64, 64), initial_bounds);
  for angle in [0.0, 0.1, 0.3, std::f64::consts::FRAC_PI_4, 1.2] {
    origin_view.set_view(ViewportView::new(Point::new(0.0, 0.0), f64::MIN_POSITIVE, angle));
    assert!(origin_view.is_valid());
    assert_eq!(origin_view.pose().rotation.to_bits(), angle.to_bits());
  }

  // Huge area_span at a representable near-MAX center clamps to max_scale instead of rejecting.
  let near_max_center = Point::new(f64::MAX * 0.9, 0.0);
  let mut wide_view = CartesianSpace::new(Size::new(8, 8), initial_bounds);
  wide_view.set_view(ViewportView::new(near_max_center, f64::MAX, 0.0));
  assert!(wide_view.is_valid());
  assert!((wide_view.pose().center.x - near_max_center.x).abs() <= wide_view.scale_inv * 4.0);
  assert!(wide_view.scale_inv < f64::MAX / 8.0);

  // Exact singleton scale envelope (`min_scale == max_scale`) remains representable and clamps
  // rather than being rejected as unrepresentable (`max_scale < min_scale`).
  let singleton_size = Size::new(37_514_996, 1);
  let singleton_center = Point::new(f64::from_bits(0x7fef_ffff_dc39_10d3), 0.0);
  let (min_scale, max_scale) =
    CartesianSpace::scale_envelope(singleton_size, singleton_center, 0.0);
  assert_eq!(min_scale.to_bits(), max_scale.to_bits());
  let mut singleton_view = CartesianSpace::new(singleton_size, initial_bounds);
  singleton_view.set_view(ViewportView::new(singleton_center, 1.0, 0.0));
  assert!(singleton_view.is_valid());
  assert_eq!(singleton_view.scale_inv.to_bits(), min_scale.to_bits());
}

#[test]
fn rotated_validity_bounds_and_resize_clamping() {
  let initial_bounds = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
  let (cos_r, sin_r) = (0.6_f64, 0.8_f64);
  let overflow_corner = CartesianSpace {
    image_size: Size::new(4, 4),
    origin: Point::new(f64::MAX * 0.7, 0.0),
    scale_inv: f64::MAX * 0.2,
    rotation: sin_r.atan2(cos_r),
    step_cos: f64::MAX * 0.2 * cos_r,
    step_sin: f64::MAX * 0.2 * sin_r,
  };
  assert!(overflow_corner.origin.x.is_finite());
  assert!(!overflow_corner.is_valid());
  assert!(
    !CartesianSpace {
      scale_inv: f64::INFINITY,
      step_cos: f64::INFINITY,
      ..CartesianSpace::new(Size::new(4, 4), initial_bounds)
    }
    .is_valid()
  );
  assert!(
    !CartesianSpace { rotation: f64::NAN, ..CartesianSpace::new(Size::new(4, 4), initial_bounds) }
      .is_valid()
  );
  // Negative scale_inv on a rotated space must be rejected even though |step_cos| > 0.
  assert!(
    !CartesianSpace {
      image_size: Size::new(4, 4),
      origin: Point::new(0.0, 0.0),
      scale_inv: -1.0,
      rotation: 0.7,
      step_cos: -0.7_f64.cos(),
      step_sin: -0.7_f64.sin(),
    }
    .is_valid()
  );

  let diagonal = std::f64::consts::FRAC_PI_4;
  assert!(
    !CartesianSpace::from_center_scale_and_rotation(
      Size::new(4, 4),
      Point::new(1.0, 0.0),
      f64::EPSILON * 9.0,
      diagonal,
    )
    .is_valid()
  );
  let diagonal_above = CartesianSpace::from_center_scale_and_rotation(
    Size::new(4, 4),
    Point::new(1.0, 0.0),
    f64::EPSILON * 12.0,
    diagonal,
  );
  assert!(diagonal_above.is_valid());
  assert_ne!(diagonal_above.transform_point(Point::new(1.0, 0.0)), diagonal_above.origin);
  assert_ne!(diagonal_above.transform_point(Point::new(0.0, 1.0)), diagonal_above.origin);

  // Reject poses whose area span (`scale_inv * sqrt(w * h)`) overflows f64::MAX even when all
  // four corners stay finite (e.g., centered 1000x1000 at scale_inv = 2.0e305 across rotations).
  for angle in [0.0, diagonal] {
    let span_overflow = CartesianSpace::from_center_scale_and_rotation(
      Size::new(1_000, 1_000),
      Point::new(0.0, 0.0),
      2.0e305,
      angle,
    );
    assert!(span_overflow.origin.x.is_finite() && span_overflow.origin.y.is_finite());
    assert!(!span_overflow.is_valid());
  }
}

#[test]
fn rotated_resize_clamps_origin_non_origin_and_near_max_centers() {
  let diagonal = std::f64::consts::FRAC_PI_4;
  let mut rotated_origin = CartesianSpace::from_center_scale_and_rotation(
    Size::new(4, 4),
    Point::new(0.0, 0.0),
    f64::MIN_POSITIVE / diagonal.cos(),
    diagonal,
  );
  assert!(rotated_origin.is_valid());
  rotated_origin.set_image_size(Size::new(3_840, 2_160));
  assert!(rotated_origin.is_valid());

  let mut rotated_non_origin = CartesianSpace::from_center_scale_and_rotation(
    Size::new(4, 4),
    Point::new(1.0, 0.0),
    f64::EPSILON * 12.0,
    diagonal,
  );
  assert!(rotated_non_origin.is_valid());
  rotated_non_origin.set_image_size(Size::new(3_840, 2_160));
  assert!(rotated_non_origin.is_valid());
  assert_ne!(rotated_non_origin.transform_point(Point::new(1.0, 0.0)), rotated_non_origin.origin);

  let near_max_scale = (f64::MAX * ROTATED_MIN_PIXEL_RELATIVE_STEP) * 4.0;
  let near_max_coord = f64::MAX - 16.0 * near_max_scale;
  let mut rotated_near_max = CartesianSpace::from_center_scale_and_rotation(
    Size::new(8, 8),
    Point::new(near_max_coord, near_max_coord),
    near_max_scale,
    diagonal,
  );
  assert!(rotated_near_max.is_valid());
  rotated_near_max.set_image_size(Size::new(3_840, 2_160));
  assert!(rotated_near_max.is_valid());
  assert!(rotated_near_max.pose().center.x > 0.0);
  assert!(rotated_near_max.pose().center.y > 0.0);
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
  Rotate { delta_rotation: f64, ux: f64, uy: f64 },
  SetView { center_x: f64, center_y: f64, area_span: f64, rotation: f64 },
  Zoom { factor: f64, ux: f64, uy: f64 },
}

fn viewport_op_strategy() -> impl Strategy<Value = ViewportOp> {
  prop_oneof![
    (-500.0_f64..=500.0, -500.0_f64..=500.0).prop_map(|(dx, dy)| ViewportOp::Pan { dx, dy }),
    (2_u32..=2_048, 2_u32..=2_048).prop_map(|(width, height)| ViewportOp::Resize { width, height }),
    (0.0_f64..=1.0, 0.0_f64..=1.0, -std::f64::consts::PI..=std::f64::consts::PI)
      .prop_map(|(ux, uy, delta_rotation)| ViewportOp::Rotate { delta_rotation, ux, uy },),
    (
      -10.0_f64..=10.0,
      -10.0_f64..=10.0,
      1.0e-3_f64..=20.0,
      -std::f64::consts::TAU..=std::f64::consts::TAU,
    )
      .prop_map(|(center_x, center_y, area_span, rotation)| ViewportOp::SetView {
        center_x,
        center_y,
        area_span,
        rotation,
      }),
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
    rotation in prop_oneof![Just(0.0_f64), -std::f64::consts::PI..=std::f64::consts::PI],
  ) {
    let mut space = CartesianSpace::new(
      Size::new(width, height),
      Rect::new(Point::new(origin_x, origin_y), Size::new(extent_w, extent_h)),
    );
    if rotation != 0.0 {
      space.rotate(Point::new(f64::from(width) * 0.5, f64::from(height) * 0.5), rotation);
    }
    for zoom_step in [0.0, 40.0] {
      if zoom_step > 0.0 {
        space.zoom(Point::new(f64::from(width) * 0.5, f64::from(height) * 0.5), zoom_step);
      }
      prop_assert!(space.is_valid());
      prop_assert!(space.scale_inv >= f64::MIN_POSITIVE);
      for px in [0, width / 2, width - 2] {
        prop_assert_ne!(
          space.transform_point(Point::new(f64::from(px), 0.0)),
          space.transform_point(Point::new(f64::from(px + 1), 0.0)),
        );
      }
      for py in [0, height / 2, height - 2] {
        prop_assert_ne!(
          space.transform_point(Point::new(0.0, f64::from(py))),
          space.transform_point(Point::new(0.0, f64::from(py + 1))),
        );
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
    rotation in prop_oneof![Just(0.0_f64), -std::f64::consts::PI..=std::f64::consts::PI],
  ) {
    let mut initial = CartesianSpace::new(
      Size::new(width, height),
      Rect::new(Point::new(origin_x, origin_y), Size::new(extent, extent)),
    );
    if rotation != 0.0 {
      initial.rotate(Point::new(f64::from(width) * 0.5, f64::from(height) * 0.5), rotation);
    }
    let anchor = Point::new(ux * f64::from(width), uy * f64::from(height));
    let before = initial.transform_point(anchor);

    let mut zoomed = initial;
    zoomed.zoom(anchor, factor);
    prop_assert!(zoomed.is_valid());
    let after = zoomed.transform_point(anchor);

    let max_span = (f64::from(width.max(height)) * zoomed.scale_inv).abs();
    let mag_x = before.x.abs().max(initial.origin.x.abs()).max(zoomed.origin.x.abs()).max(max_span).max(1.0);
    let mag_y = before.y.abs().max(initial.origin.y.abs()).max(zoomed.origin.y.abs()).max(max_span).max(1.0);
    prop_assert!((after.x - before.x).abs() <= 32.0 * f64::EPSILON * mag_x);
    prop_assert!((after.y - before.y).abs() <= 32.0 * f64::EPSILON * mag_y);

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
        ViewportOp::Pan { dx, dy } => space.transform_view(ViewTransform {
          offset: Point::new(dx, dy),
          ..ViewTransform::default()
        }),
        ViewportOp::Resize { width, height } => {
          current_size = Size::new(width, height);
          space.set_image_size(current_size);
        }
        ViewportOp::Rotate { delta_rotation, ux, uy } => {
          space.transform_view(ViewTransform {
            anchor: Point::new(ux * f64::from(current_size.width), uy * f64::from(current_size.height)),
            delta_rotation,
            ..ViewTransform::default()
          });
        }
        ViewportOp::SetView { center_x, center_y, area_span, rotation } => {
          space.set_view(ViewportView::new(Point::new(center_x, center_y), area_span, rotation));
        }
        ViewportOp::Zoom { factor, ux, uy } => {
          space.transform_view(ViewTransform {
            anchor: Point::new(ux * f64::from(current_size.width), uy * f64::from(current_size.height)),
            log_scale: factor,
            ..ViewTransform::default()
          });
        }
      }
      prop_assert!(space.is_valid());
      prop_assert!(space.scale_inv >= f64::MIN_POSITIVE);
      prop_assert_ne!(space.transform_point(Point::new(0.0, 0.0)), space.transform_point(Point::new(1.0, 0.0)));
      prop_assert_ne!(space.transform_point(Point::new(0.0, 0.0)), space.transform_point(Point::new(0.0, 1.0)));
    }
  }
}
