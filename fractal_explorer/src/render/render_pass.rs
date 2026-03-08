use crate::cartesian_space::{Point, Rect, Size};
use crate::palette::Rgb;
use crate::safe_image::SafeImageView;

pub const RENDER_PASS_COUNT: usize = 9;
pub const FINAL_PASS_INDEX: usize = RENDER_PASS_COUNT - 1;

pub const RENDER_PASSES: [RenderPass; RENDER_PASS_COUNT] = [
  RenderPass { step: 64, samples: 1 },
  RenderPass { step: 16, samples: 1 },
  RenderPass { step: 4, samples: 1 },
  RenderPass { step: 2, samples: 1 },
  RenderPass { step: 1, samples: 1 },
  RenderPass { step: 1, samples: 2 },
  RenderPass { step: 1, samples: 4 },
  RenderPass { step: 1, samples: 8 },
  RenderPass { step: 1, samples: 16 },
];

#[derive(Clone, Copy, Debug)]
pub struct RenderPass {
  pub step: u32,
  pub samples: u32,
}

impl RenderPass {
  pub fn sample_count(self, width: u32, height: u32) -> u64 {
    let pixels = u64::from(width.div_ceil(self.step)) * u64::from(height.div_ceil(self.step));
    pixels * self.samples_per_pixel()
  }

  pub fn samples_per_pixel(self) -> u64 {
    u64::from(self.samples) * u64::from(self.samples)
  }

  pub fn draw_pixel(self, image: &SafeImageView, view_pixel: Point<u32>, color: Rgb) {
    if self.step > 1 {
      image.fill_rect(Rect::new(view_pixel, Size::new(self.step, self.step)), color);
    } else {
      image.set_pixel(view_pixel, color);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn sample_count() {
    assert_eq!(RenderPass { step: 10, samples: 1 }.sample_count(100, 100), 100);
    assert_eq!(RenderPass { step: 3, samples: 1 }.sample_count(10, 10), 16);
    assert_eq!(RenderPass { step: 1, samples: 1 }.sample_count(100, 100), 10_000);
    assert_eq!(RenderPass { step: 1, samples: 2 }.sample_count(100, 100), 40_000);
    assert_eq!(RenderPass { step: 1, samples: 64 }.sample_count(3840, 2160), 33_973_862_400);
  }
}
