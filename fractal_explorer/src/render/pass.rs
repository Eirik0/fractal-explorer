use crate::cartesian_space::{Point, Rect, Size};
use crate::palette::Rgb;
use crate::safe_image::SafeImageView;

const NUM_PASSES: usize = 9;
pub const FINAL_PASS_INDEX: usize = NUM_PASSES - 1;

pub const PASSES: [RenderPass; NUM_PASSES] = [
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

const _: () = {
  let mut index = 0;
  while index < PASSES.len() {
    assert!(PASSES[index].step > 0);
    assert!(PASSES[index].samples.is_power_of_two());
    index += 1;
  }
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RenderPass {
  pub step: u32,
  pub samples: u32,
}

impl RenderPass {
  pub const fn grid_size(self, size: Size<u32>) -> Size<u32> {
    Size::new(size.width.div_ceil(self.step), size.height.div_ceil(self.step))
  }
  pub fn samples_remaining(self, start: Point<u32>, size: Size<u32>) -> u64 {
    if start.y >= size.height {
      return 0;
    }
    let rows = (size.height - start.y).div_ceil(self.step);
    let full_row_pixels = size.width.div_ceil(self.step);
    let first_row_pixels = size.width.saturating_sub(start.x).div_ceil(self.step);

    (u64::from(first_row_pixels) + u64::from(rows - 1) * u64::from(full_row_pixels)) * self.samples_per_pixel()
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
  fn test_samples_remaining() {
    assert_eq!(RenderPass { step: 10, samples: 1 }.samples_remaining(Point::new(0, 0), Size::new(100, 100)), 100);
    assert_eq!(RenderPass { step: 3, samples: 1 }.samples_remaining(Point::new(0, 0), Size::new(10, 10)), 16);
    assert_eq!(RenderPass { step: 1, samples: 1 }.samples_remaining(Point::new(0, 0), Size::new(100, 100)), 10_000);
    assert_eq!(RenderPass { step: 1, samples: 2 }.samples_remaining(Point::new(0, 0), Size::new(100, 100)), 40_000);
    assert_eq!(RenderPass { step: 1, samples: 64 }.samples_remaining(Point::new(0, 0), Size::new(3840, 2160)), 33_973_862_400);
  }

  #[test]
  fn test_samples_remaining_with_start_and_completed_bounds() {
    let pass = RenderPass { step: 2, samples: 1 };
    let size = Size::new(10, 10);
    assert_eq!(pass.samples_remaining(Point::new(0, 0), size), 25);
    assert_eq!(pass.samples_remaining(Point::new(0, 2), size), 20);
    assert_eq!(pass.samples_remaining(Point::new(2, 0), size), 24);
    assert_eq!(pass.samples_remaining(Point::new(1, 0), size), 25);
    assert_eq!(pass.samples_remaining(Point::new(9, 8), size), 1);
    assert_eq!(pass.samples_remaining(Point::new(8, 8), size), 1);
    assert_eq!(pass.samples_remaining(Point::new(0, 10), size), 0);
  }

  #[test]
  fn test_all_passes_samples_remaining_matches_visited_loop_steps() {
    for pass in PASSES {
      let step = usize::try_from(pass.step).expect("step fits in usize");
      for size in [Size::new(17, 13), Size::new(65, 3)] {
        for start in [Point::new(0, 0), Point::new(4, 2), Point::new(16, 5)] {
          let mut visited_pixels = 0_u64;
          for y in (start.y..size.height).step_by(step) {
            let start_x = if y == start.y { start.x } else { 0 };
            for _ in (start_x..size.width).step_by(step) {
              visited_pixels += 1;
            }
          }
          assert_eq!(pass.samples_remaining(start, size), visited_pixels * pass.samples_per_pixel());
        }
      }
    }
  }
}
