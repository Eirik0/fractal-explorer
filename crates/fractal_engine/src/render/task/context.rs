use std::cell::Cell;
use std::fmt;

use fractal_core::{CartesianSpace, TaskControl};

use super::super::config::RenderConfig;
use super::super::pass::PassMask;
use super::super::wake::FrameWakeLatch;
use crate::fractals::KernelDispatch;

const SAMPLES_FLUSH_STRIDE: u32 = 64;

/// Cooperative time-slice deadline backed by a host-injected monotonic microsecond clock.
#[derive(Clone, Copy)]
pub struct YieldBudget<'a> {
  now_micros: &'a dyn Fn() -> u64,
  deadline_micros: u64,
}

impl<'a> YieldBudget<'a> {
  #[must_use]
  pub const fn new(deadline_micros: u64, now_micros: &'a dyn Fn() -> u64) -> Self {
    Self { now_micros, deadline_micros }
  }

  #[inline]
  fn is_expired(&self) -> bool {
    (self.now_micros)() >= self.deadline_micros
  }
}

impl fmt::Debug for YieldBudget<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("YieldBudget")
      .field("deadline_micros", &self.deadline_micros)
      .finish_non_exhaustive()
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

/// Mutually exclusive execution mode controlling cooperative time-slicing vs. threaded wake edges.
#[derive(Clone, Copy, Debug)]
pub(super) enum TaskMode<'a> {
  Unbounded,
  WakeLatch { latch: &'a FrameWakeLatch },
  Cooperative { budget: YieldBudget<'a> },
}

#[derive(Debug)]
#[must_use]
pub(super) struct TaskContext<'a> {
  config: &'a RenderConfig,
  cartesian_space: CartesianSpace,
  control: &'a TaskControl,
  dispatch: KernelDispatch,
  mode: TaskMode<'a>,
  samples: SampleCounter,
}

impl<'a> TaskContext<'a> {
  pub(super) fn new(
    config: &'a RenderConfig,
    cartesian_space: CartesianSpace,
    control: &'a TaskControl,
    mode: TaskMode<'a>,
  ) -> Self {
    Self {
      config,
      cartesian_space,
      control,
      dispatch: KernelDispatch::detect(),
      mode,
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
    self.samples.record(self.control, self.yield_budget(), pixels, samples)
  }

  #[inline]
  pub(super) fn trigger_frame_wake(&self) {
    if let TaskMode::WakeLatch { latch } = self.mode {
      latch.trigger();
    }
  }

  #[inline]
  pub(super) fn check_or_trigger_interrupt(&self) -> bool {
    if self.control.is_interrupted() {
      return true;
    }
    // Require >= 1 completed unit of work per slice so a slow pixel never stalls a cooperative
    // budget.
    // proof-ref: concurrency_01#cooperative-time-slice-monotonic-progress
    if self.samples.made_progress.get()
      && self.yield_budget().is_some_and(|budget| budget.is_expired())
    {
      self.control.request_yield();
      return true;
    }
    false
  }

  #[inline]
  const fn yield_budget(&self) -> Option<YieldBudget<'a>> {
    match self.mode {
      TaskMode::Cooperative { budget } => Some(budget),
      TaskMode::Unbounded | TaskMode::WakeLatch { .. } => None,
    }
  }
}

impl Drop for TaskContext<'_> {
  fn drop(&mut self) {
    self.samples.flush(self.control);
  }
}

#[cfg(test)]
#[path = "context_test.rs"]
mod tests;
