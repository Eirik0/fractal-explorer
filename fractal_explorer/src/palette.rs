/// A simple RGB color.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb {
  pub r: u8,
  pub g: u8,
  pub b: u8,
}

impl Rgb {
  pub const fn new(r: u8, g: u8, b: u8) -> Self {
    Self { r, g, b }
  }

  pub const fn from_u32(val: u32) -> Self {
    let [r, g, b, _] = val.to_le_bytes();
    Self { r, g, b }
  }

  pub const fn to_u32(self) -> u32 {
    u32::from_le_bytes([self.r, self.g, self.b, 255])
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_rgb_conversion() {
    let color = Rgb::new(0xEE, 0xFF, 0xC0);
    assert_eq!(color.to_u32(), 0xFFC0_FFEE);
    assert_eq!(Rgb::from_u32(0xFFC0_FFEE), color);
  }
}
