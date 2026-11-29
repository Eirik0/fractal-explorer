const MIN_ZOOM_FACTOR: f64 = -0.5;
const MAX_ZOOM_FACTOR: f64 = 0.5;
// Ensures `origin < origin + size * scale_inv` across IEEE-754 exponent boundaries.
const MIN_VIEWPORT_ULP_COUNT: f64 = f64::EPSILON * 4.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point<T> {
  pub x: T,
  pub y: T,
}

impl<T> Point<T> {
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
  pub const fn new(width: T, height: T) -> Self {
    Self { width, height }
  }
}

impl Size<u32> {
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
  pub const fn new(origin: Point<T>, size: Size<T>) -> Self {
    Self { origin, size }
  }
}

/// Manages the affine transformation from pixel coordinates to a bounded area within a continuous Cartesian domain (ℝ²).
///
/// Preserves square pixels across aspect ratios.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CartesianSpace {
  image_size: Size<u32>,
  origin: Point<f64>,
  scale_inv: f64,
}

impl CartesianSpace {
  /// Creates a new `CartesianSpace`, expanding `bounds` to match the aspect ratio of `image_size`.
  pub fn new(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    assert!(image_size.width > 0 && image_size.height > 0, "image dimensions must be non-zero");
    Self::from_bounds(image_size, bounds)
  }

  pub const fn transform_x(&self, image_x: f64) -> f64 {
    image_x.mul_add(self.scale_inv, self.origin.x)
  }

  pub const fn transform_y(&self, image_y: f64) -> f64 {
    image_y.mul_add(self.scale_inv, self.origin.y)
  }

  /// Resets the Cartesian viewport to `bounds`, expanding to match the current image aspect ratio.
  pub fn set_bounds(&mut self, bounds: Rect<f64>) {
    *self = Self::from_bounds(self.image_size, bounds);
  }

  /// Updates the target image dimensions while preserving the Cartesian viewport center, area, and square pixels.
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
    if candidate.has_precision() {
      *self = candidate;
      return;
    }

    let min_scale = ((center.x.abs() * MIN_VIEWPORT_ULP_COUNT) / f64::from(image_size.width))
      .max((center.y.abs() * MIN_VIEWPORT_ULP_COUNT) / f64::from(image_size.height));
    *self = Self::from_center_and_scale(image_size, center, min_scale);
  }

  pub fn translate(&mut self, offset: Point<f64>) {
    let candidate = Self {
      image_size: self.image_size,
      origin: Point::new(self.transform_x(offset.x), self.transform_y(offset.y)),
      scale_inv: self.scale_inv,
    };
    if candidate.has_precision() {
      *self = candidate;
    }
  }

  /// Zooms centered on a specific pixel coordinate.
  ///
  /// Linearly scales pixel size (`new_scale = old_scale * (1.0 - zoom_factor)`), clamping `zoom_factor` to `[-0.5, 0.5]` per
  /// step so fast scroll-wheel bursts never invert bounds, and stopping cleanly at the `f64` mantissa precision limit.
  pub fn zoom(&mut self, center: Point<f64>, zoom_factor: f64) {
    let clamped_factor = zoom_factor.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
    let scale_inv = self.scale_inv * (1.0 - clamped_factor);
    let scale_delta = self.scale_inv - scale_inv;
    let candidate = Self {
      image_size: self.image_size,
      origin: Point::new(center.x.mul_add(scale_delta, self.origin.x), center.y.mul_add(scale_delta, self.origin.y)),
      scale_inv,
    };
    if candidate.has_precision() {
      *self = candidate;
    }
  }

  fn from_bounds(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    assert!(bounds.size.width > 0.0 && bounds.size.height > 0.0, "cartesian bounds dimensions must be positive");
    let center = Point::new(bounds.size.width.mul_add(0.5, bounds.origin.x), bounds.size.height.mul_add(0.5, bounds.origin.y));
    let scale_inv = (bounds.size.width / f64::from(image_size.width)).max(bounds.size.height / f64::from(image_size.height));
    Self::from_center_and_scale(image_size, center, scale_inv)
  }

  fn from_center_and_scale(image_size: Size<u32>, center: Point<f64>, scale_inv: f64) -> Self {
    Self {
      image_size,
      origin: Point::new(
        (-0.5 * f64::from(image_size.width)).mul_add(scale_inv, center.x),
        (-0.5 * f64::from(image_size.height)).mul_add(scale_inv, center.y),
      ),
      scale_inv,
    }
  }

  fn has_precision(&self) -> bool {
    self.origin.x < self.transform_x(f64::from(self.image_size.width))
      && self.origin.y < self.transform_y(f64::from(self.image_size.height))
  }
}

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
    let _ = CartesianSpace::new(Size::new(0, 600), Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
  }

  #[test]
  fn test_extreme_zoom_clamps_without_inverting() {
    let mut space = CartesianSpace::new(Size::new(800, 600), Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));

    space.zoom(Point::new(400.0, 300.0), 1.0);
    assert!(space.has_precision());

    space.zoom(Point::new(400.0, 300.0), 5.0);
    assert!(space.has_precision());

    space.zoom(Point::new(400.0, 300.0), -5.0);
    assert!(space.has_precision());
  }

  #[test]
  fn test_deep_zoom_mantissa_floor_resize_and_zoom_out_recovery() {
    let mut space = CartesianSpace::new(Size::new(1_920, 1_080), Rect::new(Point::new(-0.85, 0.0), Size::new(0.2, 0.2)));

    for _ in 0..60 {
      space.zoom(Point::new(960.0, 540.0), 0.5);
    }
    assert!(space.has_precision());

    let saturated = space;
    space.zoom(Point::new(960.0, 540.0), 0.5);
    assert_eq!(space, saturated);

    space.set_image_size(Size::new(480, 1_080));
    assert!(space.has_precision());

    let width_at_floor = space.transform_x(480.0) - space.transform_x(0.0);
    space.zoom(Point::new(240.0, 540.0), -0.5);
    assert!(space.transform_x(480.0) - space.transform_x(0.0) > width_at_floor);
  }

  #[test]
  fn test_translate_and_set_bounds_round_trip() {
    let initial_bounds = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
    let initial = CartesianSpace::new(Size::new(800, 600), initial_bounds);
    let mut moved = initial;

    moved.translate(Point::new(100.0, -50.0));
    assert!(moved.transform_x(0.0) > initial.transform_x(0.0));
    assert!(moved.transform_y(0.0) < initial.transform_y(0.0));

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
    let initial_area = (initial_right - initial_left) * (initial_bottom - initial_top);

    space.set_image_size(Size::new(300, 900));
    let portrait_area =
      (space.transform_x(300.0) - space.transform_x(0.0)) * (space.transform_y(900.0) - space.transform_y(0.0));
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
    let scale_inv = 0.25 * 2.0_f64.powi(-55);
    let mut space =
      CartesianSpace { image_size: Size::new(3, 3), origin: Point::new(0.25 - 2.0_f64.powi(-55), 0.0), scale_inv };
    assert!(space.has_precision());

    let before_pan = space;
    space.translate(Point::new(4.0, 0.0));
    assert_eq!(space, before_pan);
    assert!(space.has_precision());

    space.zoom(Point::new(1.5, 1.5), -0.1);
    assert!(space.scale_inv > scale_inv);
    assert!(space.has_precision());
  }
}
