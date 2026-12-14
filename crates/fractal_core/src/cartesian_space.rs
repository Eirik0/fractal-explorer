const MIN_ZOOM_FACTOR: f64 = -0.5;
const MAX_ZOOM_FACTOR: f64 = 0.5;
// Ensures adjacent pixels remain >= 2 ULPs apart across IEEE-754 exponent boundaries
// (doc-ref: math_01_ieee754_and_kernels.md#per-pixel-mantissa-ulp-floor-and-subnormal-guard).
const MIN_PIXEL_RELATIVE_STEP: f64 = f64::EPSILON * 4.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point<T> {
  pub x: T,
  pub y: T,
}

impl<T> Point<T> {
  #[must_use]
  pub const fn new(x: T, y: T) -> Self {
    Self { x, y }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size<T> {
  pub width: T,
  pub height: T,
}

impl<T> Size<T> {
  #[must_use]
  pub const fn new(width: T, height: T) -> Self {
    Self { width, height }
  }
}

impl Size<u32> {
  #[inline]
  #[must_use]
  pub fn area(self) -> u64 {
    u64::from(self.width) * u64::from(self.height)
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect<T> {
  pub origin: Point<T>,
  pub size: Size<T>,
}

impl<T> Rect<T> {
  #[must_use]
  pub const fn new(origin: Point<T>, size: Size<T>) -> Self {
    Self { origin, size }
  }
}

/// Maps pixel coordinates (`+y` downward) to the mathematical complex plane (`+Im` upward).
///
/// Stores `origin` at the top-left corner `(left_re, top_im)` and keeps target pixel dimensions
/// private solely to preserve square-pixel aspect-ratio invariants (`SafeImage` is the sole public
/// authority on framebuffer dimensions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CartesianSpace {
  image_size: Size<u32>,
  origin: Point<f64>,
  scale_inv: f64,
}

impl CartesianSpace {
  /// Creates a new `CartesianSpace`, expanding `bounds` to match the aspect ratio of `image_size`.
  #[must_use]
  pub fn new(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    assert!(image_size.width > 0 && image_size.height > 0, "image dimensions must be non-zero");
    Self::from_bounds(image_size, bounds)
  }

  /// Resets the Cartesian viewport to `bounds`, expanding to match the current image aspect ratio.
  pub fn set_bounds(&mut self, bounds: Rect<f64>) {
    *self = Self::from_bounds(self.image_size, bounds);
  }

  /// Updates the target image dimensions while preserving the Cartesian viewport center, area, and
  /// square pixels.
  pub fn set_image_size(&mut self, image_size: Size<u32>) {
    assert!(image_size.width > 0 && image_size.height > 0, "image dimensions must be non-zero");
    if self.image_size == image_size {
      return;
    }
    let center = Point::new(
      self.transform_x(f64::from(self.image_size.width) * 0.5),
      self.transform_y(f64::from(self.image_size.height) * 0.5),
    );
    let old_pixels = f64::from(self.image_size.width) * f64::from(self.image_size.height);
    let new_pixels = f64::from(image_size.width) * f64::from(image_size.height);
    let target_scale = self.scale_inv * (old_pixels / new_pixels).sqrt();

    let candidate = Self::from_center_and_scale(image_size, center, target_scale);
    if candidate.is_valid() {
      *self = candidate;
      return;
    }

    let max_center = center.x.abs().max(center.y.abs());
    let max_dim = f64::from(image_size.width.max(image_size.height));
    let min_scale = ((max_center * MIN_PIXEL_RELATIVE_STEP)
      / (1.0 - max_dim * MIN_PIXEL_RELATIVE_STEP))
      .max(f64::MIN_POSITIVE);
    let max_scale = ((f64::MAX - max_center) * 0.5) / max_dim;
    let (fallback_center, clamped_scale) = if max_scale < min_scale {
      let max_allowed = f64::MAX - max_dim * min_scale;
      (
        Point::new(
          center.x.clamp(-max_allowed, max_allowed),
          center.y.clamp(-max_allowed, max_allowed),
        ),
        min_scale,
      )
    } else if target_scale < min_scale {
      (center, min_scale)
    } else {
      (center, max_scale)
    };
    let fallback = Self::from_center_and_scale(image_size, fallback_center, clamped_scale);
    assert!(fallback.is_valid(), "clamped resize must produce valid f64 precision");
    *self = fallback;
  }

  pub fn translate(&mut self, offset: Point<f64>) {
    let candidate = Self {
      image_size: self.image_size,
      origin: Point::new(self.transform_x(offset.x), self.transform_y(offset.y)),
      scale_inv: self.scale_inv,
    };
    if candidate.is_valid() {
      *self = candidate;
    }
  }

  /// Zooms centered on a specific pixel coordinate.
  ///
  /// Uses exponential scaling (`new_scale = old_scale * (-zoom_factor).exp()`), clamping
  /// `zoom_factor` to `[-0.5, 0.5]` per step, and stopping cleanly at the `f64` per-pixel precision
  /// floor or finite overflow ceiling.
  ///
  /// See `doc-ref: math_01_ieee754_and_kernels.md#exponential-zoom-anchor-invariance`.
  pub fn zoom(&mut self, center: Point<f64>, zoom_factor: f64) {
    let clamped_factor = zoom_factor.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
    let scale_inv = self.scale_inv * (-clamped_factor).exp();
    let scale_delta = self.scale_inv - scale_inv;
    let candidate = Self {
      image_size: self.image_size,
      origin: Point::new(
        self.origin.x + center.x * scale_delta,
        self.origin.y - center.y * scale_delta,
      ),
      scale_inv,
    };
    if candidate.is_valid() {
      *self = candidate;
    }
  }

  #[inline]
  #[must_use]
  pub const fn transform_x(&self, image_x: f64) -> f64 {
    image_x * self.scale_inv + self.origin.x
  }

  #[inline]
  #[must_use]
  pub const fn transform_y(&self, image_y: f64) -> f64 {
    self.origin.y - image_y * self.scale_inv
  }

  fn from_bounds(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    assert!(
      bounds.size.width.is_finite()
        && bounds.size.height.is_finite()
        && bounds.size.width > 0.0
        && bounds.size.height > 0.0,
      "cartesian bounds dimensions must be finite and positive"
    );
    let center = Point::new(
      bounds.origin.x + bounds.size.width * 0.5,
      bounds.origin.y + bounds.size.height * 0.5,
    );
    let scale_inv = (bounds.size.width / f64::from(image_size.width))
      .max(bounds.size.height / f64::from(image_size.height));
    let space = Self::from_center_and_scale(image_size, center, scale_inv);
    assert!(space.is_valid(), "cartesian bounds must maintain valid f64 precision");
    space
  }

  fn from_center_and_scale(image_size: Size<u32>, center: Point<f64>, scale_inv: f64) -> Self {
    Self {
      image_size,
      origin: Point::new(
        center.x - 0.5 * f64::from(image_size.width) * scale_inv,
        center.y + 0.5 * f64::from(image_size.height) * scale_inv,
      ),
      scale_inv,
    }
  }

  fn is_valid(&self) -> bool {
    if !self.scale_inv.is_finite() || self.scale_inv < f64::MIN_POSITIVE {
      return false;
    }
    let end_x = self.transform_x(f64::from(self.image_size.width));
    let end_y = self.transform_y(f64::from(self.image_size.height));
    if !self.origin.x.is_finite()
      || !self.origin.y.is_finite()
      || !end_x.is_finite()
      || !end_y.is_finite()
    {
      return false;
    }
    let max_coord = self.origin.x.abs().max(end_x.abs()).max(self.origin.y.abs()).max(end_y.abs());
    let min_scale = (max_coord * MIN_PIXEL_RELATIVE_STEP).max(f64::MIN_POSITIVE);
    self.scale_inv >= min_scale && self.origin.x < end_x && self.origin.y > end_y
  }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<Point<f64>>();
  assert_send_sync::<Size<u32>>();
  assert_send_sync::<Rect<u32>>();
  assert_send_sync::<CartesianSpace>();
};

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_size_area_does_not_overflow_u32() {
    let size = Size::new(65_536, 65_537);
    assert_eq!(size.area(), 4_295_032_832);
  }

  #[test]
  #[should_panic(expected = "image dimensions must be non-zero")]
  fn test_zero_image_size_panics_at_construction() {
    let _unused = CartesianSpace::new(
      Size::new(0, 600),
      Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)),
    );
  }

  #[test]
  fn test_extreme_zoom_clamps_without_inverting() {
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
  fn test_zoom_is_exponential_and_reversible() {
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
  fn test_deep_zoom_per_pixel_ulp_floor_resize_and_zoom_out_recovery() {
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
  fn test_origin_deep_zoom_and_extreme_zoom_out_preserve_valid_bounds() {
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
  fn test_upward_imaginary_axis_and_zoom_anchor_invariance() {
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
  fn test_translate_and_set_bounds_round_trip() {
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
  fn test_resize_round_trip_preserves_center_area_and_bounds() {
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
  fn test_translate_across_exponent_boundary_preserves_precision_and_zoom_out() {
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
}
