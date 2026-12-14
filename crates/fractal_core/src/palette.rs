const DEFAULT_COLOR_STEPS: [ColorStep; 5] = [
  ColorStep { color: Rgb::new(0, 7, 100), steps: 32 },
  ColorStep { color: Rgb::new(32, 107, 203), steps: 48 },
  ColorStep { color: Rgb::new(237, 255, 255), steps: 64 },
  ColorStep { color: Rgb::new(255, 170, 0), steps: 48 },
  ColorStep { color: Rgb::new(120, 14, 72), steps: 64 },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb {
  pub r: u8,
  pub g: u8,
  pub b: u8,
}

impl Rgb {
  pub const BLACK: Self = Self::new(0, 0, 0);
  pub const WHITE: Self = Self::new(255, 255, 255);

  #[must_use]
  pub const fn new(r: u8, g: u8, b: u8) -> Self {
    Self { r, g, b }
  }

  #[inline]
  #[must_use]
  pub const fn to_u32(self) -> u32 {
    u32::from_le_bytes([self.r, self.g, self.b, 255])
  }

  #[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "interpolated channel values remain within 0.0..=255.0"
  )]
  fn fade_to_color(current: Self, next: Self, percent: f64) -> Self {
    let current_r = f64::from(current.r);
    let current_g = f64::from(current.g);
    let current_b = f64::from(current.b);
    let r = percent * (f64::from(next.r) - current_r) + current_r;
    let g = percent * (f64::from(next.g) - current_g) + current_g;
    let b = percent * (f64::from(next.b) - current_b) + current_b;
    Self::new(r.round() as u8, g.round() as u8, b.round() as u8)
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColorStep {
  pub color: Rgb,
  pub steps: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Palette {
  colors: Vec<Rgb>,
  steps: Box<[ColorStep]>,
}

impl Default for Palette {
  fn default() -> Self {
    Self::new(&DEFAULT_COLOR_STEPS)
  }
}

impl Palette {
  pub const INTERIOR_COLOR: Rgb = Rgb::BLACK;

  /// Falls back to a single white color when `color_steps` is empty.
  #[must_use]
  pub fn new(color_steps: &[ColorStep]) -> Self {
    let steps: Box<[ColorStep]> = color_steps.into();
    let total_steps = color_steps
      .iter()
      .map(|s| usize::try_from(s.steps).expect("color steps fit in usize"))
      .fold(0usize, usize::saturating_add);
    let mut colors = Vec::with_capacity(total_steps);
    for (i, current_color) in color_steps.iter().enumerate() {
      let step_count = current_color.steps;
      let next_color = &color_steps[(i + 1) % color_steps.len()];
      for step in 0..step_count {
        let percent = f64::from(step) / f64::from(step_count);
        colors.push(Rgb::fade_to_color(current_color.color, next_color.color, percent));
      }
    }
    if colors.is_empty() {
      colors.push(Rgb::WHITE);
    }
    Self { colors, steps }
  }

  #[must_use]
  pub const fn steps(&self) -> &[ColorStep] {
    &self.steps
  }

  #[inline]
  #[must_use]
  pub fn color(&self, i: u32, max_iterations: u32) -> Rgb {
    if i == max_iterations {
      Self::INTERIOR_COLOR
    } else {
      self.colors[(i as usize) % self.colors.len()]
    }
  }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<Rgb>();
  assert_send_sync::<ColorStep>();
  assert_send_sync::<Palette>();
};

#[cfg(test)]
#[path = "palette_test.rs"]
mod tests;
