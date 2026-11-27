const MIN_ZOOM_FACTOR: f64 = -0.5;
const MAX_ZOOM_FACTOR: f64 = 0.5;

/// A point in 2D space.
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

/// The size of a 2D object, such as a bounding box or rectangle.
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

/// A rectangle in 2D space, defined by its position and size.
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
/// Preserves square pixels by automatically expanding the visible bounds to match the target image's aspect ratio.
#[derive(Clone, Copy, Debug)]
pub struct CartesianSpace {
  image_size: Size<u32>,
  bounds: Rect<f64>,
  scale: f64,
  scale_inv: f64,
}

impl CartesianSpace {
  /// Creates a new `CartesianSpace`, expanding `bounds` to match the aspect ratio of `image_size`.
  pub fn new(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    assert!(image_size.width > 0 && image_size.height > 0, "image dimensions must be non-zero");
    let mut cs = Self { image_size, bounds, scale: 1.0, scale_inv: 1.0 };
    cs.normalize();
    cs
  }

  pub fn transform_x(&self, image_x: f64) -> f64 {
    image_x.mul_add(self.scale_inv, self.bounds.origin.x)
  }

  pub fn transform_y(&self, image_y: f64) -> f64 {
    image_y.mul_add(self.scale_inv, self.bounds.origin.y)
  }

  pub fn set_image_size(&mut self, image_size: Size<u32>) {
    assert!(image_size.width > 0 && image_size.height > 0, "image dimensions must be non-zero");
    self.image_size = image_size;
    self.normalize();
  }

  /// Moves the Cartesian viewport by the given offset in pixels.
  pub fn translate(&mut self, offset: Point<f64>) {
    self.bounds.origin.x += offset.x / self.scale;
    self.bounds.origin.y += offset.y / self.scale;
  }

  /// Zooms centered on a specific pixel coordinate.
  ///
  /// Linearly scales view size (`new_size = old_size * (1.0 - zoom_factor)`), clamping `zoom_factor` to `[-0.5, 0.5]` per
  /// step so fast scroll-wheel bursts never invert bounds, and ignoring steps at `f64` subnormal/overflow limits.
  pub fn zoom(&mut self, center: Point<f64>, zoom_factor: f64) {
    let clamped_factor = zoom_factor.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
    let width_delta = self.bounds.size.width * clamped_factor;
    let height_delta = self.bounds.size.height * clamped_factor;

    let x = width_delta.mul_add(center.x / f64::from(self.image_size.width), self.bounds.origin.x);
    let y = height_delta.mul_add(center.y / f64::from(self.image_size.height), self.bounds.origin.y);
    let (width, height) = (self.bounds.size.width - width_delta, self.bounds.size.height - height_delta);

    if width == 0.0 || height == 0.0 || !width.is_finite() || !height.is_finite() || !x.is_finite() || !y.is_finite() {
      return;
    }

    self.bounds = Rect::new(Point::new(x, y), Size::new(width, height));
    self.normalize();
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

    self.scale = f64::from(self.image_size.width) / self.bounds.size.width;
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
    assert!(space.transform_x(0.0) < space.transform_x(800.0));
    assert!(space.transform_y(0.0) < space.transform_y(600.0));

    space.zoom(Point::new(400.0, 300.0), 5.0);
    assert!(space.transform_x(0.0) < space.transform_x(800.0));
    assert!(space.transform_y(0.0) < space.transform_y(600.0));
  }

  #[test]
  fn test_subnormal_zoom_exhaustion_stays_finite() {
    let mut space = CartesianSpace::new(Size::new(800, 600), Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));

    for _ in 0..1_200 {
      space.zoom(Point::new(400.0, 300.0), 0.5);
    }
    assert!(space.transform_x(400.0).is_finite());
    assert!(space.transform_y(300.0).is_finite());
  }
}
