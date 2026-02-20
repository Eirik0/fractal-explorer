use std::ops::Mul;

/// A point in 2D space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point<T> {
  /// The x coordinate.
  pub x: T,
  /// The y coordinate.
  pub y: T,
}

/// The size of a 2D object, such as a bounding box or rectangle, defined by its width and height.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size<T> {
  /// The width.
  pub width: T,
  /// The height.
  pub height: T,
}

impl<T> Size<T>
where
  T: Mul<Output = T> + Copy,
{
  /// Returns the area of the size (width * height).
  pub fn area(self) -> T {
    self.width * self.height
  }
}

/// A rectangle in 2D space, defined by its position and size.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect<T> {
  /// The origin (top-left corner) of the rectangle.
  pub origin: Point<T>,
  /// The size of the rectangle.
  pub size: Size<T>,
}

/// Manages the affine transformation from pixel coordinates to a bounded area within a continuous Cartesian domain (ℝ²).
///
/// This struct facilitates a change of basis, mapping pixel coordinates (originating at `(0, 0)`) to points within a
/// defined rectangular region of the real plane. It preserves square pixels by automatically expanding the visible bounds
/// to match the target image's aspect ratio upon initialization or modification. Additionally, it provides translation
/// methods that support sub-pixel precision for coordinate mapping.
#[derive(Clone, Copy, Debug)]
pub struct CartesianSpace {
  image_size: Size<u32>,
  bounds: Rect<f64>,
  scale: f64,
  scale_inv: f64,
}

impl CartesianSpace {
  /// Creates a new `CartesianSpace` with the given image dimensions and initial bounds.
  ///
  /// The bounds are automatically expanded to match the aspect ratio of the image.
  pub fn new(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    let mut cs = Self { image_size, bounds, scale: 1.0, scale_inv: 1.0 };
    cs.normalize();
    cs
  }

  /// Returns the current image size.
  pub const fn image_size(&self) -> Size<u32> {
    self.image_size
  }

  /// Converts an x-coordinate from pixel coordinates to Cartesian space.
  pub fn transform_x(&self, image_x: f64) -> f64 {
    image_x.mul_add(self.scale_inv, self.bounds.origin.x)
  }

  /// Converts a y-coordinate from pixel coordinates to Cartesian space.
  pub fn transform_y(&self, image_y: f64) -> f64 {
    image_y.mul_add(self.scale_inv, self.bounds.origin.y)
  }

  /// Updates the image size and expands the bounds to maintain the aspect ratio.
  pub fn set_image_size(&mut self, image_size: Size<u32>) {
    self.image_size = image_size;
    self.normalize();
  }

  /// Translates the Cartesian viewport by the given offset in pixels.
  ///
  /// # Arguments
  ///
  /// * `image_offset` - The translation vector in pixels.
  #[allow(dead_code)]
  pub fn translate(&mut self, image_offset: Point<f64>) {
    self.bounds.origin.x += image_offset.x / self.scale;
    self.bounds.origin.y += image_offset.y / self.scale;
  }

  /// Zooms in or out centered on a specific pixel coordinate.
  ///
  /// # Arguments
  ///
  /// * `center` - The coordinate of the zoom center in pixels.
  /// * `zoom_factor` - The amount to zoom. Positive values zoom in (shrink the view), while negative values zoom out (expand
  ///   the view).
  ///
  /// # Warning
  ///
  /// This implementation linearly reduces the view size by subtracting a fraction of the current dimensions: `new_size =
  /// old_size * (1.0 - zoom_factor)`.
  ///
  /// Consequently, a value of `1.0` implies a 100% reduction in view size (singularity), and values `> 1.0` will invert the
  /// axes. Standard usage expects small values (e.g., `0.1`).
  pub fn zoom(&mut self, center: Point<f64>, zoom_factor: f64) {
    let width_delta = self.bounds.size.width * zoom_factor;
    let height_delta = self.bounds.size.height * zoom_factor;

    let x = width_delta.mul_add(center.x / f64::from(self.image_size.width), self.bounds.origin.x);
    let y = height_delta.mul_add(center.y / f64::from(self.image_size.height), self.bounds.origin.y);
    let (width, height) = (self.bounds.size.width - width_delta, self.bounds.size.height - height_delta);
    self.bounds = Rect { origin: Point { x, y }, size: Size { width, height } };

    self.normalize();
  }

  /// Expands the bounds to match the aspect ratio of the image resolution.
  ///
  /// This ensures that pixels are square by expanding the bounds so their aspect ratio matches that of the image's. It also
  /// recalculates the coordinate scaling factors.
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
    self.bounds = Rect { origin: Point { x, y }, size: Size { width, height } };

    self.scale = f64::from(self.image_size.width) / self.bounds.size.width;
    self.scale_inv = self.bounds.size.width / f64::from(self.image_size.width);
  }
}
