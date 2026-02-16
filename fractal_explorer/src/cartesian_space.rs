#[derive(Clone, Debug)]
pub struct CartesianSpace {
  x0: f64,
  y0: f64,
  width: f64,
  height: f64,
  image_width: u32,
  image_height: u32,
  scale: f64,
  scale_inv: f64,
}

impl CartesianSpace {
  pub fn new(image_width: u32, image_height: u32, x0: f64, y0: f64, width: f64, height: f64) -> Self {
    let mut cs = Self { x0, y0, width, height, image_width, image_height, scale: 1.0, scale_inv: 1.0 };
    cs.set_bounds(x0, y0, width, height);
    cs
  }

  pub fn set_size(&mut self, image_width: u32, image_height: u32) {
    self.image_width = image_width;
    self.image_height = image_height;
    self.set_bounds(self.x0, self.y0, self.width, self.height);
  }

  pub fn get_x(&self, image_x: f64) -> f64 {
    image_x.mul_add(self.scale_inv, self.x0)
  }

  pub fn get_y(&self, image_y: f64) -> f64 {
    image_y.mul_add(self.scale_inv, self.y0)
  }

  #[allow(dead_code)]
  pub fn get_width(&self, image_width: f64) -> f64 {
    image_width * self.scale_inv
  }

  #[allow(dead_code)]
  pub fn get_image_x(&self, x: f64) -> f64 {
    self.scale * (x - self.x0)
  }

  #[allow(dead_code)]
  pub fn get_image_y(&self, y: f64) -> f64 {
    self.scale * (y - self.y0)
  }

  #[allow(dead_code)]
  pub fn get_image_width(&self, width: f64) -> f64 {
    self.scale * width
  }

  #[allow(dead_code)]
  pub const fn image_width(&self) -> u32 {
    self.image_width
  }

  #[allow(dead_code)]
  pub const fn image_height(&self) -> u32 {
    self.image_height
  }

  #[allow(dead_code)]
  pub fn translate(&mut self, image_x: f64, image_y: f64) {
    self.x0 += image_x / self.scale;
    self.y0 += image_y / self.scale;
  }

  #[allow(dead_code)]
  pub fn zoom(&mut self, percent: f64) {
    let (dx, dy) = (self.width * percent, self.height * percent);
    self.set_bounds(self.x0 + dx, self.y0 + dy, -dx.mul_add(2.0, self.width), -dy.mul_add(2.0, self.height));
  }

  #[allow(dead_code)]
  pub fn zoom_at(&mut self, percent: f64, x: f64, y: f64) {
    let (dx2, dy2) = (2.0 * self.width * percent, 2.0 * self.height * percent);
    let (x0, y0) =
      (dx2.mul_add(x / f64::from(self.image_width), self.x0), dy2.mul_add(y / f64::from(self.image_height), self.y0));
    self.set_bounds(x0, y0, self.width - dx2, self.height - dy2);
  }

  pub fn set_bounds(&mut self, x0: f64, y0: f64, width: f64, height: f64) {
    let image_aspect_ratio = f64::from(self.image_width) / f64::from(self.image_height);
    let aspect_ratio = width / height;

    let (x0, y0, width, height) = if image_aspect_ratio > aspect_ratio {
      let new_width = height * image_aspect_ratio;
      (x0 - (new_width - width) / 2.0, y0, new_width, height)
    } else {
      let new_height = width / image_aspect_ratio;
      (x0, y0 - (new_height - height) / 2.0, width, new_height)
    };

    self.x0 = x0;
    self.y0 = y0;
    self.width = width;
    self.height = height;
    self.scale = f64::from(self.image_width) / self.width;
    self.scale_inv = self.width / f64::from(self.image_width);
  }
}
