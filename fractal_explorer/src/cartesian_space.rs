#[derive(Clone, Copy, Debug)]
pub struct Rect<T> {
  pub x: T,
  pub y: T,
  pub width: T,
  pub height: T,
}

#[derive(Clone, Copy, Debug)]
pub struct CartesianSpace {
  bounds: Rect<f64>,
  image_width: u32,
  image_height: u32,
  scale: f64,
  scale_inv: f64,
}

impl CartesianSpace {
  pub fn new(image_width: u32, image_height: u32, x: f64, y: f64, width: f64, height: f64) -> Self {
    let mut cs = Self { bounds: Rect { x, y, width, height }, image_width, image_height, scale: 1.0, scale_inv: 1.0 };
    cs.adjust_bounds();
    cs
  }

  pub fn set_image_size(&mut self, image_width: u32, image_height: u32) {
    self.image_width = image_width;
    self.image_height = image_height;
    self.adjust_bounds();
  }

  pub fn get_x(&self, image_x: f64) -> f64 {
    image_x.mul_add(self.scale_inv, self.bounds.x)
  }

  pub fn get_y(&self, image_y: f64) -> f64 {
    image_y.mul_add(self.scale_inv, self.bounds.y)
  }

  pub const fn image_width(&self) -> u32 {
    self.image_width
  }

  pub const fn image_height(&self) -> u32 {
    self.image_height
  }

  #[allow(dead_code)]
  // TODO move
  pub fn translate(&mut self, image_x: f64, image_y: f64) {
    self.bounds.x += image_x / self.scale;
    self.bounds.y += image_y / self.scale;
  }

  /// Zooms in or out centered on a specific pixel coordinate.
  ///
  /// # Arguments
  ///
  /// * `x` - The x coordinate of the zoom center in pixels.
  /// * `y` - The y coordinate of the zoom center in pixels.
  /// * `zoom_factor` - The amount to zoom. Positive values zoom in (shrink the view), while negative values zoom out (expand
  ///   the view). **Warning:** This implementation uses a linear subtraction. A value of `0.5` implies a 100% reduction in
  ///   view size (singularity), and values `> 0.5` will invert the axes. Standard usage expects small values (e.g., `0.05`).
  pub fn zoom(&mut self, x: f64, y: f64, zoom_factor: f64) {
    let width_delta = 2.0 * self.bounds.width * zoom_factor;
    let height_delta = 2.0 * self.bounds.height * zoom_factor;

    let x = width_delta.mul_add(x / f64::from(self.image_width), self.bounds.x);
    let y = height_delta.mul_add(y / f64::from(self.image_height), self.bounds.y);

    self.bounds = Rect { x, y, width: self.bounds.width - width_delta, height: self.bounds.height - height_delta };
    self.adjust_bounds();
  }

  /// Adjusts the bounds to match the aspect ratio of the image resolution.
  ///
  /// This ensures that pixels are square by expanding the bounds so their aspect ration matches that of the image's. It also
  /// recalculates the coordinate scaling factors.
  fn adjust_bounds(&mut self) {
    let Rect { x, y, width, height } = self.bounds;

    let image_aspect_ratio = f64::from(self.image_width) / f64::from(self.image_height);
    let aspect_ratio = width / height;

    let (x, y, width, height) = if image_aspect_ratio > aspect_ratio {
      let new_width = height * image_aspect_ratio;
      (x - (new_width - width) / 2.0, y, new_width, height)
    } else {
      let new_height = width / image_aspect_ratio;
      (x, y - (new_height - height) / 2.0, width, new_height)
    };

    self.bounds = Rect { x, y, width, height };
    self.scale = f64::from(self.image_width) / self.bounds.width;
    self.scale_inv = self.bounds.width / f64::from(self.image_width);
  }
}
