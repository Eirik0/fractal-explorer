use std::num::NonZeroU32;

use fractal_core::{Point, Size};

use super::*;

#[test]
fn renderer_drains_queued_channel_bursts_and_shuts_down_cleanly() {
  let two = NonZeroU32::new(2).unwrap();
  let (sender, receiver) = mpsc::channel();
  let frame_state = Arc::new(Mutex::new(FrameState::new()));
  let mut renderer =
    Renderer::new(RenderConfig::new(two), Arc::clone(&frame_state), &sender, receiver);
  let size = Size::new(8, 8);
  let mut last_idle = None;

  let mut updated_config = RenderConfig::new(two);
  updated_config.max_iterations = 64;
  sender
    .send(Message::Render { command: RenderCommand::SetConfig { config: updated_config } })
    .unwrap();
  sender
    .send(Message::Render { command: RenderCommand::Pan { offset: Point::new(2.0, 0.0) } })
    .unwrap();

  assert!(renderer.handle_command(RenderCommand::SetSize { size }).is_continue());
  assert_eq!(frame_state.lock().unwrap().snapshot(size, &mut last_idle).unwrap().render_id, 1);

  // Queue a Shutdown while workers are active so `drain_and_finish` exits cleanly.
  sender.send(Message::Shutdown).unwrap();
  assert!(renderer.handle_pause().is_break());
}
