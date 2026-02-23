/// A simple RGB color.
#[derive(Clone, Copy, Debug)]
pub struct Rgb {
  pub r: u8,
  pub g: u8,
  pub b: u8,
}

impl Rgb {
  pub const fn new(r: u8, g: u8, b: u8) -> Self {
    Self { r, g, b }
  }

  pub fn to_u32(self) -> u32 {
    u32::from(self.r) | (u32::from(self.g) << 8) | (u32::from(self.b) << 16) | (255 << 24)
  }
}

#[allow(clippy::cast_possible_truncation)]
pub const fn get_color(i: u32, max_iterations: u32) -> Rgb {
  if i == max_iterations {
    Rgb::new(0, 0, 0)
  } else {
    // A simple RGB gradient function
    let r = i.wrapping_mul(2) as u8;
    let g = i.wrapping_mul(5) as u8;
    let b = i.wrapping_mul(13) as u8;
    Rgb::new(r, g, b)
  }
}
