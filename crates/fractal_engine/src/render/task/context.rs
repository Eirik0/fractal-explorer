use std::cell::Cell;
use std::fmt;

use fractal_core::{CartesianSpace, TaskControl};

use super::super::config::RenderConfig;
use super::super::pass::PassMask;
use crate::fractals::KernelDispatch;

const SAMPLES_FLUSH_STRIDE: u32 = 64;

/// Cooperative time-slice deadline backed by a host-injected monotonic microsecond clock.
#[derive(Clone, Copy)]
pub struct YieldBudget<'a> {
  now_us: &'a dyn Fn() -> u64,
  deadline_us: u64,
}

impl<'a> YieldBudget<'a> {
  #[must_use]
  pub const fn new(deadline_us: u64, now_us: &'a dyn Fn() -> u64) -> Self {
    Self { now_us, deadline_us }
  }

  #[inline]
  fn is_expired(&self) -> bool {
    (self.now_us)() >= self.deadline_us
  }
}

impl fmt::Debug for YieldBudget<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("YieldBudget").field("deadline_us", &self.deadline_us).finish_non_exhaustive()
  }
}

#[derive(Debug)]
pub(super) enum StepOutcome<W> {
  Cancelled,
  Complete,
  Split { left: W, right: Option<W> },
  Yield { work: W },
}

#[derive(Debug)]
struct SampleCounter {
  remaining: Cell<u64>,
  pixels_since_flush: Cell<u32>,
  made_progress: Cell<bool>,
}

impl SampleCounter {
  const fn new(remaining: u64) -> Self {
    Self {
      remaining: Cell::new(remaining),
      pixels_since_flush: Cell::new(0),
      made_progress: Cell::new(false),
    }
  }

  fn record(
    &self,
    control: &TaskControl,
    yield_budget: Option<YieldBudget<'_>>,
    pixels: u32,
    samples: u64,
  ) -> bool {
    self.made_progress.set(true);
    let remaining = self.remaining.get().saturating_sub(samples);
    self.remaining.set(remaining);
    let since_flush = self.pixels_since_flush.get() + pixels;
    if since_flush >= SAMPLES_FLUSH_STRIDE || samples >= u64::from(SAMPLES_FLUSH_STRIDE) {
      control.set_samples_remaining(remaining);
      self.pixels_since_flush.set(0);
      if yield_budget.is_some_and(|budget| budget.is_expired()) {
        control.request_yield();
      }
      true
    } else {
      self.pixels_since_flush.set(since_flush);
      false
    }
  }

  fn flush(&self, control: &TaskControl) {
    control.set_samples_remaining(self.remaining.get());
    self.pixels_since_flush.set(0);
  }
}

#[derive(Debug)]
pub(super) struct TaskContext<'a> {
  config: &'a RenderConfig,
  cartesian_space: CartesianSpace,
  control: &'a TaskControl,
  dispatch: KernelDispatch,
  yield_budget: Option<YieldBudget<'a>>,
  samples: SampleCounter,
}

impl<'a> TaskContext<'a> {
  pub(super) fn new(
    config: &'a RenderConfig,
    cartesian_space: CartesianSpace,
    control: &'a TaskControl,
    yield_budget: Option<YieldBudget<'a>>,
  ) -> Self {
    Self {
      config,
      cartesian_space,
      control,
      dispatch: KernelDispatch::detect(),
      yield_budget,
      samples: SampleCounter::new(control.samples_remaining()),
    }
  }

  pub(super) const fn config(&self) -> &'a RenderConfig {
    self.config
  }

  pub(super) const fn cartesian_space(&self) -> CartesianSpace {
    self.cartesian_space
  }

  pub(super) const fn control(&self) -> &'a TaskControl {
    self.control
  }

  pub(super) const fn dispatch(&self) -> KernelDispatch {
    self.dispatch
  }

  pub(super) const fn passes(&self) -> PassMask {
    self.config.passes
  }

  pub(super) fn record_samples(&self, pixels: u32, samples: u64) -> bool {
    self.samples.record(self.control, self.yield_budget, pixels, samples)
  }

  #[inline]
  pub(super) fn check_or_trigger_interrupt(&self) -> bool {
    if self.control.is_interrupted() {
      return true;
    }
    // Require >= 1 completed unit of work per slice so a slow pixel never stalls a cooperative
    // budget
    // (doc-ref: concurrency_01_atomics_and_tiles.md#cooperative-time-slice-monotonic-progress).
    if self.samples.made_progress.get()
      && self.yield_budget.is_some_and(|budget| budget.is_expired())
    {
      self.control.request_yield();
      return true;
    }
    false
  }
}

impl Drop for TaskContext<'_> {
  fn drop(&mut self) {
    self.samples.flush(self.control);
  }
}

#[cfg(test)]
mod tests {
  use std::num::NonZeroU32;
  use std::sync::Arc;

  use fractal_core::{Point, Rect, SafeImage, Size};

  use super::*;
  use crate::render::pass::RenderPass;
  use crate::render::task::sampler::PassSampler;

  #[test]
  fn test_sample_counter_batches_relaxed_stores_flushes_large_batches_and_flushes_on_context_drop()
  {
    let control = TaskControl::new(200, true);
    let counter = SampleCounter::new(200);
    for _ in 0..(SAMPLES_FLUSH_STRIDE - 1) {
      assert!(!counter.record(&control, None, 1, 1));
    }
    assert_eq!(control.samples_remaining(), 200);

    assert!(counter.record(&control, None, 1, 1));
    let after_stride = 200 - u64::from(SAMPLES_FLUSH_STRIDE);
    assert_eq!(control.samples_remaining(), after_stride);

    assert!(counter.record(&control, None, 1, u64::from(SAMPLES_FLUSH_STRIDE)));
    assert_eq!(control.samples_remaining(), after_stride - u64::from(SAMPLES_FLUSH_STRIDE));

    let config = RenderConfig::new(NonZeroU32::MIN);
    let size = Size::new(1, 1);
    let image = Arc::new(SafeImage::new(size));
    let view = image.as_view();
    let cartesian_space =
      CartesianSpace::new(size, Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
    let drop_control = TaskControl::new(10, false);
    {
      let ctx = TaskContext::new(&config, cartesian_space, &drop_control, None);
      let sampler = PassSampler::new(&ctx, &view, RenderPass { step: 1, samples: 1 });
      let row = sampler.prepare_row(0);
      assert!(sampler.sample_row_pixel(Point::new(0, 0), row).is_ok());
      assert_eq!(drop_control.samples_remaining(), 10);
    }
    assert_eq!(drop_control.samples_remaining(), 9);
  }
}
