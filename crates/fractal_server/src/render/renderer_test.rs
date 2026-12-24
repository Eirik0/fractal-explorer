use std::num::NonZeroU32;
use std::thread;

use fractal_core::{Point, Size, ViewTransform};
use fractal_engine::render::{FrameCursor, FrameUpdate};

use super::*;

fn poll_coherent_frame(
  frame_state: &Arc<Mutex<SharedFrameState>>,
  cursor: &mut FrameCursor,
  expected_client_id: u64,
  size: Size<u32>,
) -> FrameUpdate {
  loop {
    let mut shared = frame_state.lock().unwrap();
    assert_eq!(shared.applied_client_id, expected_client_id);
    if let Some(frame) = cursor.poll(&mut shared.frame_state, size) {
      return frame;
    }
    drop(shared);
    thread::yield_now();
  }
}

#[test]
fn renderer_drains_queued_channel_bursts_and_shuts_down_cleanly() {
  let two = NonZeroU32::new(2).unwrap();
  let (sender, receiver) = mpsc::channel();
  let frame_state = Arc::new(Mutex::new(SharedFrameState::new()));
  let frame_notify = Arc::new(Notify::new());
  let mut renderer = Renderer::new(
    RenderConfig::new(two),
    Arc::clone(&frame_state),
    frame_notify,
    &sender,
    receiver,
  );
  let size = Size::new(8, 8);

  let mut updated_config = RenderConfig::new(two);
  updated_config.max_iterations = 64;
  sender.send(Message::BeginSession { client_id: 7 }).unwrap();
  sender
    .send(Message::Render { seq: 2, command: RenderCommand::SetConfig { config: updated_config } })
    .unwrap();
  sender
    .send(Message::Render {
      seq: 3,
      command: RenderCommand::TransformView {
        transform: ViewTransform { offset: Point::new(2.0, 0.0), ..ViewTransform::default() },
      },
    })
    .unwrap();

  assert!(renderer.handle_command(1, RenderCommand::SetSize { size }).is_continue());
  let mut cursor = FrameCursor::new();
  let frame = poll_coherent_frame(&frame_state, &mut cursor, 7, size);
  assert_eq!(frame.render_id, 1);
  assert_eq!(frame.acknowledged_seq, 3);

  // When a `BeginSession` drains during an in-flight batch without any trailing `Render`,
  // `PendingBatch::reset_acknowledged_seq` must zero out the prior client's sequence number.
  sender.send(Message::BeginSession { client_id: 8 }).unwrap();
  assert!(
    renderer
      .handle_command(
        99,
        RenderCommand::TransformView {
          transform: ViewTransform { offset: Point::new(1.0, 0.0), ..ViewTransform::default() },
        },
      )
      .is_continue()
  );
  let mut handoff_cursor = FrameCursor::new();
  let handoff_frame = poll_coherent_frame(&frame_state, &mut handoff_cursor, 8, size);
  assert_eq!(handoff_frame.acknowledged_seq, 0);

  // Queue a Shutdown while workers are active so `drain_and_finish` exits cleanly.
  sender.send(Message::Shutdown).unwrap();
  assert!(renderer.handle_pause().is_break());
}
