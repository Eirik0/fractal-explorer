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
    let mut tile_words = Vec::new();
    let mut final_ack_seq = 0_u32;
    let mut completed = false;

    while Instant::now() < deadline {
      let (frame, render_active) = reader.poll_frame(1, target_size, &mut cursor);
      if let Some(frame) = frame {
        final_ack_seq = frame.acknowledged_seq;
        let stride = target_size.width as usize;
        for &rect in &frame.tiles {
          let w = rect.size.width as usize;
          let h = rect.size.height as usize;
          tile_words.resize(w * h, [0_u8; 4]);
          frame.image.copy_rect_le_bytes(rect, &mut tile_words);
          for (row, source_row) in tile_words.chunks_exact(w).enumerate() {
            let destination = (rect.origin.y as usize + row) * stride + rect.origin.x as usize;
            for (pixel, &bytes) in canvas[destination..destination + w].iter_mut().zip(source_row) {
              *pixel = u32::from_le_bytes(bytes);
            }
          }
        }
        if !render_active {
          assert_eq!(frame.completed_passes, frame.enabled_passes);
          completed = true;
          break;
        }
      }
      thread::sleep(Duration::from_millis(2));
    }

    assert!(completed, "render completed within timeout");
    assert_eq!(final_ack_seq, 4);
    assert!(canvas.iter().all(|&pixel| pixel != 0));
    let (idle_frame, idle_active) = reader.poll_frame(1, target_size, &mut cursor);
    assert!(idle_frame.is_none());
    assert!(!idle_active);
    let (stale_frame, stale_active) = reader.poll_frame(2, target_size, &mut cursor);
    assert!(stale_frame.is_none());
    assert!(!stale_active);
  }
}
