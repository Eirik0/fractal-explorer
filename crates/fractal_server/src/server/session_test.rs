use std::thread;
use std::time::Duration;

use fractal_engine::render::{PassMask, RenderStrategy};

use super::*;

#[test]
fn client_command_updates_client_size_and_session_handoff_preserves_new_client() {
  let app_state = AppState::new(NonZeroU32::new(2).unwrap(), ServerAuth::new_for_test(3000), false);
  let (stale_guard, _) = app_state.connect_client();
  let stale_client_id = stale_guard.client_id();
  assert!(
    app_state
      .handle_command_if_active(stale_client_id, ClientCommand::Resize { size: Size::new(8, 8) })
  );

  // Connecting a newer client resets expected_size to None and marks the previous client stale.
  let (active_guard, _) = app_state.connect_client();
  let active_client_id = active_guard.client_id();
  let mut stale_last_idle = None;
  assert!(matches!(
    app_state.snapshot_frame_if_active(stale_client_id, &mut stale_last_idle),
    FramePoll::Stale
  ));
  assert!(matches!(
    app_state.snapshot_frame_if_active(active_client_id, &mut stale_last_idle),
    FramePoll::Pending
  ));

  assert!(
    app_state
      .handle_command_if_active(active_client_id, ClientCommand::Resize { size: Size::new(4, 4) })
  );
  assert!(app_state.handle_command_if_active(
    active_client_id,
    ClientCommand::ThreadSettings { thread_count: NonZeroU32::MIN }
  ));
  assert!(app_state.handle_command_if_active(
    active_client_id,
    ClientCommand::RenderSettings {
      max_iterations: 64,
      strategy: RenderStrategy::FloodFillDepthFirst,
      passes: PassMask::DEFAULT,
    },
  ));
  assert_eq!(app_state.session.lock().unwrap().expected_size, Some(Size::new(4, 4)));

  // Stale client commands, frame polls, and ConnectionGuard drop must not disturb the active
  // session.
  assert!(!app_state.handle_command_if_active(
    stale_client_id,
    ClientCommand::RenderSettings {
      max_iterations: 9_999,
      strategy: RenderStrategy::Scanline,
      passes: PassMask::DEFAULT,
    },
  ));
  assert!(matches!(
    app_state.snapshot_frame_if_active(stale_client_id, &mut stale_last_idle),
    FramePoll::Stale
  ));
  drop(stale_guard);

  let deadline = Instant::now() + Duration::from_secs(5);
  let mut last_idle = None;
  let mut completed = false;
  while Instant::now() < deadline {
    if matches!(
      app_state.snapshot_frame_if_active(active_client_id, &mut last_idle),
      FramePoll::Ready { .. }
    ) && last_idle.is_some()
    {
      completed = true;
      break;
    }
    thread::sleep(Duration::from_millis(2));
  }
  assert!(completed);
  let config = app_state.session.lock().unwrap().renderer.config();
  assert_eq!(config.max_iterations, 64);
  assert_eq!(config.thread_count(), NonZeroU32::MIN);
  drop(active_guard);
}
