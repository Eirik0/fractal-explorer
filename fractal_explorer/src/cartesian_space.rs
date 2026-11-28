const MIN_ZOOM_FACTOR: f64 = -0.5;
const MAX_ZOOM_FACTOR: f64 = 0.5;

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
  bounds: Rect<f64>,
  scale_inv: f64,
}

impl CartesianSpace {
  /// Creates a new `CartesianSpace`, expanding `bounds` to match the aspect ratio of `image_size`.
  pub fn new(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    assert!(image_size.width > 0 && image_size.height > 0, "image dimensions must be non-zero");
    let mut space = Self { image_size, bounds, scale_inv: 1.0 };
    space.normalize();
    space
  }

  pub const fn transform_x(&self, image_x: f64) -> f64 {
    image_x.mul_add(self.scale_inv, self.bounds.origin.x)
  }

  pub const fn transform_y(&self, image_y: f64) -> f64 {
    image_y.mul_add(self.scale_inv, self.bounds.origin.y)
  }

  /// Resets the Cartesian viewport to `bounds`, expanding to match the current image aspect ratio.
  pub fn set_bounds(&mut self, bounds: Rect<f64>) {
    self.bounds = bounds;
    self.normalize();
  }

  /// Updates the target image dimensions while preserving the Cartesian viewport center, area, and square pixels.
  pub fn set_image_size(&mut self, image_size: Size<u32>) {
    assert!(image_size.width > 0 && image_size.height > 0, "image dimensions must be non-zero");
    if self.image_size == image_size {
      return;
    }
    let center = Point::new(
      self.bounds.size.width.mul_add(0.5, self.bounds.origin.x),
      self.bounds.size.height.mul_add(0.5, self.bounds.origin.y),
    );
    let old_pixels = f64::from(self.image_size.width) * f64::from(self.image_size.height);
    let new_pixels = f64::from(image_size.width) * f64::from(image_size.height);

    let target_scale = self.scale_inv * (old_pixels / new_pixels).sqrt();
    let candidate = Self::from_center_and_scale(image_size, center, target_scale);
    if candidate.is_valid() {
      *self = candidate;
      return;
    }

    let width_f64 = f64::from(image_size.width);
    let height_f64 = f64::from(image_size.height);
    let min_w = (center.x.abs() * f64::EPSILON * 4.0).max(f64::MIN_POSITIVE * 4.0);
    let min_h = (center.y.abs() * f64::EPSILON * 4.0).max(f64::MIN_POSITIVE * 4.0);
    let min_scale = (min_w / width_f64).max(min_h / height_f64).max(f64::MIN_POSITIVE);

    let max_half_w = (f64::MAX - center.x.abs()) * 0.5;
    let max_half_h = (f64::MAX - center.y.abs()) * 0.5;
    let max_scale = (max_half_w / width_f64).min(max_half_h / height_f64).max(min_scale);

    *self = Self::from_center_and_scale(image_size, center, target_scale.clamp(min_scale, max_scale));
  }

  /// Moves the Cartesian viewport by the given offset in pixels, ignoring steps that would overflow finite `f64` bounds.
  pub fn translate(&mut self, offset: Point<f64>) {
    let mut candidate = *self;
    candidate.bounds.origin.x = offset.x.mul_add(self.scale_inv, self.bounds.origin.x);
    candidate.bounds.origin.y = offset.y.mul_add(self.scale_inv, self.bounds.origin.y);
    if candidate.is_valid() {
      *self = candidate;
    }
  }

  /// Zooms centered on a specific pixel coordinate.
  ///
  /// Linearly scales view size (`new_size = old_size * (1.0 - zoom_factor)`), clamping `zoom_factor` to `[-0.5, 0.5]` per
  /// step so fast scroll-wheel bursts never invert bounds, and ignoring steps at `f64` precision/overflow limits.
  pub fn zoom(&mut self, center: Point<f64>, zoom_factor: f64) {
    let clamped_factor = zoom_factor.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
    let width_delta = self.bounds.size.width * clamped_factor;
    let height_delta = self.bounds.size.height * clamped_factor;

    let x = width_delta.mul_add(center.x / f64::from(self.image_size.width), self.bounds.origin.x);
    let y = height_delta.mul_add(center.y / f64::from(self.image_size.height), self.bounds.origin.y);
    let (width, height) = (self.bounds.size.width - width_delta, self.bounds.size.height - height_delta);

    if width <= 0.0 || height <= 0.0 || !width.is_finite() || !height.is_finite() || !x.is_finite() || !y.is_finite() {
      return;
    }

    let mut candidate = *self;
    candidate.bounds = Rect::new(Point::new(x, y), Size::new(width, height));
    candidate.normalize();
    if candidate.is_valid() {
      *self = candidate;
    }
  }

  fn from_center_and_scale(image_size: Size<u32>, center: Point<f64>, scale_inv: f64) -> Self {
    let width = f64::from(image_size.width) * scale_inv;
    let height = f64::from(image_size.height) * scale_inv;
    Self {
      image_size,
      bounds: Rect::new(Point::new(width.mul_add(-0.5, center.x), height.mul_add(-0.5, center.y)), Size::new(width, height)),
      scale_inv,
    }
  }

  fn is_valid(&self) -> bool {
    let x_min = self.transform_x(0.0);
    let x_max = self.transform_x(f64::from(self.image_size.width));
    let y_min = self.transform_y(0.0);
    let y_max = self.transform_y(f64::from(self.image_size.height));
    self.scale_inv >= f64::MIN_POSITIVE
      && self.bounds.size.width.is_finite()
      && self.bounds.size.height.is_finite()
      && x_min.is_finite()
      && x_max.is_finite()
      && y_min.is_finite()
      && y_max.is_finite()
      && x_min < x_max
      && y_min < y_max
  }

  /// Expands the bounds to match the aspect ratio of the image resolution.
  fn normalize(&mut self) {
    let Rect { origin: Point { x, y }, size: Size { width, height } } = self.bounds;

    let image_aspect_ratio = f64::from(self.image_size.width) / f64::from(self.image_size.height);
    let aspect_ratio = width / height;

    let (x, y, width, height) = if image_aspect_ratio > aspect_ratio {
      let new_width = height * image_aspect_ratio;
      (x - (new_width - width) / 2.0, y, new_width, height)
    } else {
      let new_height = width / image_aspect_ratio;
      (x, y - (new_height - height) / 2.0, width, new_height)
    };
    self.bounds = Rect::new(Point::new(x, y), Size::new(width, height));
    self.scale_inv = self.bounds.size.width / f64::from(self.image_size.width);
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
    assert!(space.is_valid());

    space.zoom(Point::new(400.0, 300.0), 5.0);
    assert!(space.is_valid());

    space.zoom(Point::new(400.0, 300.0), -5.0);
    assert!(space.is_valid());
  }

  #[test]
  fn test_subnormal_and_overflow_zoom_stays_finite() {
    let mut space = CartesianSpace::new(Size::new(800, 600), Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));

    for _ in 0..1_200 {
      space.zoom(Point::new(400.0, 300.0), 0.5);
    }
    assert!(space.is_valid());

    space.set_image_size(Size::new(3_840, 2_160));
    assert!(space.is_valid());

    let width_before_zoom_out = space.transform_x(3_840.0) - space.transform_x(0.0);
    space.zoom(Point::new(1_920.0, 1_080.0), -0.5);
    assert!(space.transform_x(3_840.0) - space.transform_x(0.0) > width_before_zoom_out);

    let mut zoom_out_space = CartesianSpace::new(Size::new(800, 600), Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
    for _ in 0..2_000 {
      zoom_out_space.zoom(Point::new(0.0, 0.0), -0.5);
    }
    assert!(zoom_out_space.is_valid());

    for _ in 0..10 {
      zoom_out_space.translate(Point::new(1_000_000.0, 1_000_000.0));
      zoom_out_space.translate(Point::new(-2_000_000.0, -2_000_000.0));
    }
    assert!(zoom_out_space.is_valid());

    zoom_out_space.set_image_size(Size::new(200, 1_200));
    assert!(zoom_out_space.is_valid());

    let mut off_origin_zoom_in =
      CartesianSpace::new(Size::new(800, 600), Rect::new(Point::new(-0.8, 0.1), Size::new(0.2, 0.2)));
    for _ in 0..200 {
      off_origin_zoom_in.zoom(Point::new(400.0, 300.0), 0.5);
    }
    assert!(off_origin_zoom_in.is_valid());
    off_origin_zoom_in.set_image_size(Size::new(3_840, 2_160));
    assert!(off_origin_zoom_in.is_valid());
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
}
