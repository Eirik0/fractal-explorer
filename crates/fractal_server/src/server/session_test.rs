use std::thread;
use std::time::Duration;

use fractal_engine::render::{PassMask, RenderStrategy};

use super::*;

#[test]
fn client_command_updates_client_size_and_session_handoff_preserves_new_client() {
  let app_state = AppState::new(NonZeroU32::new(2).unwrap(), ServerAuth::new_for_test(3000), false);
  let (stale_guard, _) = app_state.connect_client();
  let stale_client_id = stale_guard.client_id();
  assert!(app_state.handle_command_if_active(
    stale_client_id,
    SequencedClientCommand { seq: 1, command: ClientCommand::Resize { size: Size::new(8, 8) } },
  ));

  // Connecting a newer client resets expected_size to None and marks the previous client stale.
  let (active_guard, _) = app_state.connect_client();
  let active_client_id = active_guard.client_id();
  let mut cursor = FrameCursor::new();
  assert!(matches!(app_state.poll_frame_if_active(stale_client_id, &mut cursor), FramePoll::Stale));
  assert!(matches!(
    app_state.poll_frame_if_active(active_client_id, &mut cursor),
    FramePoll::Pending { render_active: false }
  ));

  assert!(app_state.handle_command_if_active(
    active_client_id,
    SequencedClientCommand { seq: 1, command: ClientCommand::Resize { size: Size::new(4, 4) } },
  ));
  assert!(app_state.handle_command_if_active(
    active_client_id,
    SequencedClientCommand {
      seq: 2,
      command: ClientCommand::ThreadSettings { thread_count: NonZeroU32::MIN },
    },
  ));
  assert!(app_state.handle_command_if_active(
    active_client_id,
    SequencedClientCommand {
      seq: 3,
      command: ClientCommand::RenderSettings {
        max_iterations: 64,
        strategy: RenderStrategy::FloodFillDepthFirst,
        passes: PassMask::DEFAULT,
      },
    },
  ));
  assert_eq!(app_state.session.lock().unwrap().expected_size, Some(Size::new(4, 4)));

  // Stale client commands, frame polls, and ConnectionGuard drop must not disturb the active
  // session.
  assert!(!app_state.handle_command_if_active(
    stale_client_id,
    SequencedClientCommand {
      seq: 9,
      command: ClientCommand::RenderSettings {
        max_iterations: 9_999,
        strategy: RenderStrategy::Scanline,
        passes: PassMask::DEFAULT,
      },
    },
  ));
  assert!(matches!(app_state.poll_frame_if_active(stale_client_id, &mut cursor), FramePoll::Stale));
  drop(stale_guard);

  let deadline = Instant::now() + Duration::from_secs(5);
  let mut saw_final_seq = false;
  let mut completed = false;
  while Instant::now() < deadline {
    match app_state.poll_frame_if_active(active_client_id, &mut cursor) {
      FramePoll::Ready { frame } => {
        if frame.acknowledged_seq == 3 {
          saw_final_seq = true;
        }
      }
      FramePoll::Pending { render_active: false } if saw_final_seq => {
        completed = true;
        break;
      }
      FramePoll::Pending { .. } => thread::sleep(Duration::from_millis(2)),
      FramePoll::Stale => panic!("active client unexpectedly marked stale"),
    }
  }
  assert!(completed);
  let config = app_state.session.lock().unwrap().renderer.config();
  assert_eq!(config.max_iterations, 64);
  assert_eq!(config.thread_count(), NonZeroU32::MIN);
  drop(active_guard);
}
