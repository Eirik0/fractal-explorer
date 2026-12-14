use std::time::{Duration, Instant};

use super::*;

#[test]
fn render_handle_completes_all_passes_with_work_stealing_and_drops_cleanly() {
  for strategy in [
    RenderStrategy::FloodFillBreadthFirst,
    RenderStrategy::FloodFillDepthFirst,
    RenderStrategy::MarianiSilver,
    RenderStrategy::Scanline,
  ] {
    let mut handle = RenderHandle::new(NonZeroU32::new(4).unwrap());
    handle.set_thread_count(NonZeroU32::MIN);
    handle.set_render_settings(64, strategy, PassMask::DEFAULT);
    let target_size = Size::new(6, 4);
    handle.set_size(target_size);
    handle.set_thread_count(NonZeroU32::new(3).unwrap());

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_idle = None;
    let mut final_snapshot = None;

    while Instant::now() < deadline {
      if let Some(snapshot) = handle.snapshot_frame(target_size, &mut last_idle)
        && snapshot.cursors.is_empty()
        && last_idle.is_some()
      {
        final_snapshot = Some(snapshot);
        break;
      }
      thread::sleep(Duration::from_millis(2));
    }

    let snapshot = final_snapshot.expect("render completed within timeout");
    assert_eq!(snapshot.image.pixel_count(), 24);
    assert!(snapshot.image.pixels().all(|pixel| pixel != 0));
    assert!(handle.snapshot_frame(target_size, &mut last_idle).is_none());
  }
}
