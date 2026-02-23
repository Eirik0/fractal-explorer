use std::ops::Mul;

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

impl<T> Size<T>
where
  T: Mul<Output = T> + Copy,
{
  pub fn area(&self) -> T {
    self.width * self.height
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
  /// Creates a new `CartesianSpace`.
  ///
  /// The bounds are automatically expanded to match the aspect ratio of the image.
  pub fn new(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    let mut cs = Self { image_size, bounds, scale: 1.0, scale_inv: 1.0 };
    cs.normalize();
    cs
  }

  pub const fn image_size(&self) -> Size<u32> {
    self.image_size
  }

  pub fn transform_x(&self, image_x: f64) -> f64 {
    image_x.mul_add(self.scale_inv, self.bounds.origin.x)
  }

  pub fn transform_y(&self, image_y: f64) -> f64 {
    image_y.mul_add(self.scale_inv, self.bounds.origin.y)
  }

  pub fn set_image_size(&mut self, image_size: Size<u32>) {
    self.image_size = image_size;
    self.normalize();
  }

  /// Moves the Cartesian viewport by the given offset in pixels.
  #[allow(dead_code)]
  pub fn translate(&mut self, offset: Point<f64>) {
    self.bounds.origin.x += offset.x / self.scale;
    self.bounds.origin.y += offset.y / self.scale;
  }

  /// Zooms centered on a specific pixel coordinate.
  ///
  /// A positive `zoom_factor` zooms in.
  ///
  /// # Warning
  ///
  /// Linearly reduces view size: `new_size = old_size * (1.0 - zoom_factor)`.  A value of `1.0` implies a 100% reduction
  /// (singularity). Standard usage expects small values (e.g., `0.1`).
  pub fn zoom(&mut self, center: Point<f64>, zoom_factor: f64) {
    let width_delta = self.bounds.size.width * zoom_factor;
    let height_delta = self.bounds.size.height * zoom_factor;

    let x = width_delta.mul_add(center.x / f64::from(self.image_size.width), self.bounds.origin.x);
    let y = height_delta.mul_add(center.y / f64::from(self.image_size.height), self.bounds.origin.y);
    let (width, height) = (self.bounds.size.width - width_delta, self.bounds.size.height - height_delta);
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
