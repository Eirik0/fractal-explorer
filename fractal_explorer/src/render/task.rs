use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use super::config::RenderConfig;
use super::pass::{PASSES, RenderPass};
use super::work::RenderWork;
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::palette::Rgb;
use crate::thread_worker::Task;

pub mod interrupt {
  pub const NONE: u8 = 0;
  pub const SPLIT: u8 = 1;
  pub const CANCEL: u8 = 2;
}

#[derive(Clone, Debug)]
pub struct TaskControl {
  pub interrupt_flag: Arc<AtomicU8>,
  pub samples_remaining: Arc<AtomicU64>,
}

impl TaskControl {
  pub fn new(samples_remaining: u64) -> Self {
    Self {
      interrupt_flag: Arc::new(AtomicU8::new(interrupt::NONE)),
      samples_remaining: Arc::new(AtomicU64::new(samples_remaining)),
    }
  }
}

#[derive(Clone, Debug)]
pub struct RenderTask {
  pub config: RenderConfig,
  pub work: RenderWork,
  pub cartesian_space: CartesianSpace,
  pub control: TaskControl,
}

#[derive(Clone, Debug)]
pub enum RenderResult {
  Split { left_work: RenderWork, right_work: Option<RenderWork> },
  Complete,
  Cancelled,
}

impl Task for RenderTask {
  type Output = RenderResult;

  fn run(self) -> Self::Output {
    self.render()
  }
}

impl RenderTask {
  fn render(self) -> RenderResult {
    let Rect { origin: Point { x: x0, y: y0 }, size: Size { width, height } } = self.work.image.bounds();

    for (pass_index, &pass) in PASSES.iter().enumerate().skip(self.work.pass_index) {
      let draw_indicator = self.config.render_indicator && pass.samples == 1;
      let start = if pass_index == self.work.pass_index { self.work.start } else { Point::new(0, 0) };
      for y in (start.y..height).step_by(pass.step as usize) {
        let render_y = f64::from(y0 + y) + f64::from(pass.step) / 2.0;
        let start_x = if y == start.y { start.x } else { 0 };
        for x in (start_x..width).step_by(pass.step as usize) {
          let view_pixel = Point::new(x, y);

          if let Err(flag) = self.check_interrupt() {
            return self.result_from_interrupt(flag, view_pixel, pass_index);
          }

          if draw_indicator {
            self.draw_render_indicator(view_pixel);
          }

          let render_x = f64::from(x0 + x) + f64::from(pass.step) / 2.0;
          let color = match self.compute_color(pass, Point::new(render_x, render_y)) {
            Ok(color) => color,
            Err(flag) => return self.result_from_interrupt(flag, view_pixel, pass_index),
          };
          pass.draw_pixel(&self.work.image, view_pixel, color);

          let _ = self.control.samples_remaining.fetch_sub(pass.samples_per_pixel(), Ordering::Relaxed);
        }
      }
    }

    RenderResult::Complete
  }

  fn check_interrupt(&self) -> Result<(), u8> {
    let flag = self.control.interrupt_flag.load(Ordering::Relaxed);
    if flag == interrupt::NONE { Ok(()) } else { Err(flag) }
  }

  fn result_from_interrupt(self, flag: u8, current_pixel: Point<u32>, pass_index: usize) -> RenderResult {
    if flag == interrupt::CANCEL {
      return RenderResult::Cancelled;
    }
    let work = RenderWork::new(self.work.image, current_pixel, pass_index);
    let (left_work, right_work) = work.split();
    RenderResult::Split { left_work, right_work }
  }

  fn draw_render_indicator(&self, view_pixel: Point<u32>) {
    let Rgb { r, g, b } = self.work.image.get_pixel(view_pixel);
    let color = Rgb::new(g.wrapping_add(27), b.wrapping_add(37), r.wrapping_add(47));
    self.work.image.fill_rect(Rect::new(view_pixel, Size::new(4, 1)), color);
  }

  fn compute_color(&self, pass: RenderPass, render_point: Point<f64>) -> Result<Rgb, u8> {
    if pass.samples == 1 { Ok(self.sample_pixel(render_point)) } else { self.supersample_pixel(render_point, pass.samples) }
  }

  fn sample_pixel(&self, render_point: Point<f64>) -> Rgb {
    let point = Point::new(self.cartesian_space.transform_x(render_point.x), self.cartesian_space.transform_y(render_point.y));
    let iterations = self.config.fractal.escape_time(point, self.config.max_iterations);
    self.config.palette.get_color(iterations, self.config.max_iterations)
  }

  /// Returns the average color at `render_point`, or the `interrupt` if interrupted.
  #[allow(clippy::cast_possible_truncation)]
  fn supersample_pixel(&self, render_point: Point<f64>, factor: u32) -> Result<Rgb, u8> {
    let step = 1.0 / f64::from(factor);
    let start_offset = step / 2.0 - 0.5;
    let (start_x, start_y) = (render_point.x + start_offset, render_point.y + start_offset);
    let (mut r_sum, mut g_sum, mut b_sum) = (0u32, 0u32, 0u32);

    for sub_y in 0..factor {
      let cy = self.cartesian_space.transform_y(f64::from(sub_y).mul_add(step, start_y));
      for sub_x in 0..factor {
        self.check_interrupt()?;

        let cx = self.cartesian_space.transform_x(f64::from(sub_x).mul_add(step, start_x));
        let iterations = self.config.fractal.escape_time(Point::new(cx, cy), self.config.max_iterations);
        let color = self.config.palette.get_color(iterations, self.config.max_iterations);
        (r_sum, g_sum, b_sum) = (r_sum + u32::from(color.r), g_sum + u32::from(color.g), b_sum + u32::from(color.b));
      }
    }

    let count = factor * factor;
    Ok(Rgb::new((r_sum / count) as u8, (g_sum / count) as u8, (b_sum / count) as u8))
  }
}
