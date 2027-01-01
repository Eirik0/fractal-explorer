use fractal_core::Size;

use super::*;

#[test]
fn pending_batch_constructors_and_mutators_maintain_invariants() {
  let mut size_batch = PendingBatch::from_size(7, Size::new(64, 32));
  assert_eq!(size_batch.pending_space_size, Some(Size::new(64, 32)));
  assert_eq!(size_batch.acknowledged_seq, Some(7));
  assert!(size_batch.should_render);

  size_batch.reset_acknowledged_seq();
  assert_eq!(size_batch.acknowledged_seq, Some(0));

  let mut render_batch = PendingBatch::render(9, Some((4, -2)));
  assert_eq!(render_batch.pan_shift, Some((4, -2)));
  render_batch.pause();
  assert!(!render_batch.should_render);
  assert_eq!(render_batch.pan_shift, None);

  let mut paused = PendingBatch::paused();
  assert!(!paused.should_render);
  assert_eq!(paused.acknowledged_seq, None);
  paused.reset_acknowledged_seq();
  assert_eq!(paused.acknowledged_seq, None);
}
