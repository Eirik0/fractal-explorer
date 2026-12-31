use std::num::NonZeroU32;

use fractal_core::{Point, Rect, Size};

use super::*;

#[test]
fn sample_counter_batches_relaxed_stores_flushes_large_batches_and_flushes_on_context_drop() {
  let control = TaskControl::new(200, 0, true);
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
  let cartesian_space =
    CartesianSpace::new(Size::new(1, 1), Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
  let drop_control = TaskControl::new(10, 0, false);
  {
    let context = TaskContext::new(&config, cartesian_space, &drop_control, TaskMode::Unbounded);
    assert!(!context.record_samples(1, 1));
    assert_eq!(drop_control.samples_remaining(), 10);
  }
  let budget = YieldBudget::new(42, &|| 0);
  let debug_output = format!("{budget:?}");
  assert!(debug_output.contains("YieldBudget"), "{debug_output}");
  assert!(debug_output.contains("deadline_micros: 42"), "{debug_output}");
  assert_eq!(drop_control.samples_remaining(), 9);
}
