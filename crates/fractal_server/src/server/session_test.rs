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
  assert!(matches!(
    app_state.poll_frame_if_active(stale_client_id, &mut cursor, None),
    FramePoll::Stale
  ));
  assert!(matches!(
    app_state.poll_frame_if_active(active_client_id, &mut cursor, None),
    FramePoll::Pending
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
  assert!(matches!(
    app_state.poll_frame_if_active(stale_client_id, &mut cursor, None),
    FramePoll::Stale
  ));
  drop(stale_guard);

  wait_for_completed_seq(&app_state, active_client_id, &mut cursor, 3);
  let config = app_state.session.lock().unwrap().renderer.config();
  assert_eq!(config.max_iterations, 64);
  assert_eq!(config.thread_count(), NonZeroU32::MIN);
  drop(active_guard);
}

fn wait_for_completed_seq(
  app_state: &AppState,
  client_id: u64,
  cursor: &mut FrameCursor,
  expected_seq: u32,
) {
  let deadline = Instant::now() + Duration::from_secs(5);
  while Instant::now() < deadline {
    match app_state.poll_frame_if_active(client_id, cursor, None) {
      FramePoll::Ready { frame }
        if frame.acknowledged_seq == expected_seq
          && frame.completed_passes == frame.enabled_passes =>
      {
        return;
      }
      FramePoll::Ready { .. } | FramePoll::Pending => {
        thread::sleep(Duration::from_millis(2));
      }
      FramePoll::Stale => panic!("active client unexpectedly marked stale"),
    }
  }
  panic!("timed out waiting for completed sequence {expected_seq}");
}
