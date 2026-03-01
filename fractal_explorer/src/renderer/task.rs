use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::fractals;
use crate::palette::{self, Rgb};
use crate::safe_image::SafeImageView;
use crate::thread_worker::Task;

#[derive(Debug)]
pub struct RenderTask {
  pub sub_image: SafeImageView,
  pub cartesian_space: CartesianSpace,
  pub max_iterations: u32,
  pub is_interrupted: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug)]
enum RenderPass {
  Subsample { step: u32 },
  Normal,
  Supersample { factor: u32 },
}

impl Task for RenderTask {
  fn run(self) {
    self.render();
  }
}

impl RenderTask {
  fn render(&self) {
    let Rect { origin: Point { x: x0, y: y0 }, size: Size { width, height } } = self.sub_image.bounds();

    let passes = [
      RenderPass::Subsample { step: 64 },
      RenderPass::Subsample { step: 16 },
      RenderPass::Subsample { step: 4 },
      RenderPass::Subsample { step: 2 },
      RenderPass::Normal,
      RenderPass::Supersample { factor: 2 },
      RenderPass::Supersample { factor: 4 },
      RenderPass::Supersample { factor: 16 },
      RenderPass::Supersample { factor: 64 },
    ];

    for pass in passes {
      let step = if let RenderPass::Subsample { step } = pass { step } else { 1 };
      let half_step = f64::from(step) / 2.0;
      for y in (0..height).step_by(step as usize) {
        let image_y = f64::from(y0 + y);
        for x in (0..width).step_by(step as usize) {
          if self.is_interrupted.load(Ordering::Relaxed) {
            return;
          }

          // TODO: Temporary render indicator (keep for now)
          let Rgb { r, g, b } = self.sub_image.get_pixel(Point::new(x, y));
          let temp_color = Rgb::new(g.wrapping_add(27), b.wrapping_add(37), r.wrapping_add(47));
          self.sub_image.fill_rect(Rect::new(Point::new(x, y), Size::new(4, 1)), temp_color);

          let image_x = f64::from(x0 + x);
          let color = match pass {
            RenderPass::Subsample { .. } | RenderPass::Normal => {
              let point = Point::new(
                self.cartesian_space.transform_x(image_x + half_step),
                self.cartesian_space.transform_y(image_y + half_step),
              );
              let iterations = fractals::mandelbrot_escape_time(point, self.max_iterations);
              palette::get_color(iterations, self.max_iterations)
            }
            RenderPass::Supersample { factor } => match self.supersample_pixel(Point::new(image_x, image_y), factor) {
              Some(color) => color,
              None => return,
            },
          };

          if step == 1 {
            self.sub_image.set_pixel(Point::new(x, y), color);
          } else {
            self.sub_image.fill_rect(Rect::new(Point::new(x, y), Size::new(step, step)), color);
          }
        }
      }
    }
  }

  /// Returns the average color at `point`, or `None` if interrupted.
  #[allow(clippy::cast_possible_truncation)]
  fn supersample_pixel(&self, point: Point<f64>, factor: u32) -> Option<Rgb> {
    // TODO: consider uniformity check
    let step = 1.0 / f64::from(factor);
    let half_step = step / 2.0;
    let (mut r_sum, mut g_sum, mut b_sum) = (0u32, 0u32, 0u32);

    for sub_y in 0..factor {
      let cy = self.cartesian_space.transform_y(f64::from(sub_y).mul_add(step, point.y + half_step));
      for sub_x in 0..factor {
        if self.is_interrupted.load(Ordering::Relaxed) {
          return None;
        }

        let cx = self.cartesian_space.transform_x(f64::from(sub_x).mul_add(step, point.x + half_step));
        let iterations = fractals::mandelbrot_escape_time(Point::new(cx, cy), self.max_iterations);
        let color = palette::get_color(iterations, self.max_iterations);
        (r_sum, g_sum, b_sum) = (r_sum + u32::from(color.r), g_sum + u32::from(color.g), b_sum + u32::from(color.b));
      }
    }

    let count = factor * factor;
    Some(Rgb::new((r_sum / count) as u8, (g_sum / count) as u8, (b_sum / count) as u8))
  }
}
