use std::time::{Duration, Instant};

use fractal_engine::render::{PassMask, RenderStrategy};
use fractal_state::wire::ClientCommand;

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
    handle.begin_session(1);
    handle.apply_client_command(SequencedClientCommand {
      seq: 1,
      command: ClientCommand::ThreadSettings { thread_count: NonZeroU32::MIN },
    });
    handle.apply_client_command(SequencedClientCommand {
      seq: 2,
      command: ClientCommand::RenderSettings {
        max_iterations: 64,
        strategy,
        passes: PassMask::DEFAULT,
      },
    });
    let target_size = Size::new(6, 4);
    handle.apply_client_command(SequencedClientCommand {
      seq: 3,
      command: ClientCommand::Resize { size: target_size },
    });
    handle.apply_client_command(SequencedClientCommand {
      seq: 4,
      command: ClientCommand::ThreadSettings { thread_count: NonZeroU32::new(3).unwrap() },
    });

    let reader = handle.frame_reader();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut cursor = FrameCursor::new();
    let mut canvas = [0_u32; 24];
    let mut tile_bytes = Vec::new();
    let mut final_ack_seq = 0_u32;
    let mut completed = false;

    while Instant::now() < deadline {
      if let Some(frame) = reader.poll_frame(1, target_size, &mut cursor, None) {
        final_ack_seq = frame.acknowledged_seq;
        let stride = target_size.width as usize;
        for &tile in &frame.tiles {
          let rect = tile.rect;
          let w = rect.size.width as usize;
          tile_bytes.clear();
          frame.image.append_rect_strided_le_bytes(rect, 1, &mut tile_bytes);
          for (row, source_row) in tile_bytes.as_chunks::<4>().0.chunks_exact(w).enumerate() {
            let destination = (rect.origin.y as usize + row) * stride + rect.origin.x as usize;
            for (pixel, &bytes) in canvas[destination..destination + w].iter_mut().zip(source_row) {
              *pixel = u32::from_le_bytes(bytes);
            }
          }
        }
        if frame.completed_passes == frame.enabled_passes {
          completed = true;
          break;
        }
      }
      thread::sleep(Duration::from_millis(2));
    }

    assert!(completed, "render completed within timeout");
    assert_eq!(final_ack_seq, 4);
    assert!(canvas.iter().all(|&pixel| pixel != 0));
    assert!(reader.poll_frame(1, target_size, &mut cursor, None).is_none());
    assert!(reader.poll_frame(2, target_size, &mut cursor, None).is_none());
  }
}

#[test]
fn stale_client_poll_never_disarms_active_session_wake_latch() {
  use std::sync::atomic::{AtomicUsize, Ordering};

  let shared = Arc::new(Mutex::new(SharedFrameState::new()));
  let wakes = Arc::new(AtomicUsize::new(0));
  let wakes_clone = Arc::clone(&wakes);
  let latch = Arc::new(FrameWakeLatch::new(move || {
    wakes_clone.fetch_add(1, Ordering::Relaxed);
  }));
  let reader = FrameReader { frame_state: Arc::clone(&shared), wake_latch: Arc::clone(&latch) };

  // Session 2 is applied and has an armed wake latch; superseded session 1 polling must return
  // `None` without disarming session 2's wake latch.
  shared.lock().unwrap().applied_client_id = 2;
  latch.arm();
  let mut stale_cursor = FrameCursor::new();
  assert!(reader.poll_frame(1, Size::new(8, 8), &mut stale_cursor, None).is_none());
  latch.trigger();
  assert_eq!(wakes.load(Ordering::Relaxed), 1);

  // Active session 2 polling an idle frame_state disarms the latch cleanly.
  latch.arm();
  let mut active_cursor = FrameCursor::new();
  assert!(reader.poll_frame(2, Size::new(8, 8), &mut active_cursor, None).is_none());
  latch.trigger();
  assert_eq!(wakes.load(Ordering::Relaxed), 1);
}
