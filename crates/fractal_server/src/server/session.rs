use std::num::NonZeroU32;
use std::sync::Mutex;
use std::time::{Instant, SystemTime};

use fractal_core::Size;
use fractal_engine::render::{FrameSnapshot, RenderConfig};
use fractal_state::wire::ClientCommand;

use super::auth::ServerAuth;
#[cfg(test)]
use super::idle::IDLE_POLL_INTERVAL;
use super::idle::IdleTracker;
use crate::render::RenderHandle;

#[derive(Debug)]
pub(crate) enum FramePoll {
  Pending,
  Ready { snapshot: FrameSnapshot },
  Stale,
}

#[derive(Debug)]
struct ActiveSession {
  active_client_id: u64,
  expected_size: Option<Size<u32>>,
  renderer: RenderHandle,
}

impl ActiveSession {
  fn handle_client_command(&mut self, command: ClientCommand) {
    match command {
      ClientCommand::Resize { size } => {
        self.expected_size = Some(size);
        self.renderer.set_size(size);
      }
      ClientCommand::Pan { offset } => self.renderer.pan(offset),
      ClientCommand::Zoom { center, delta } => self.renderer.zoom(center, delta),
      ClientCommand::ResetView => self.renderer.reset_view(),
      ClientCommand::FractalSettings { fractal } => self.renderer.set_fractal_settings(fractal),
      ClientCommand::RenderSettings { max_iterations, strategy, passes } => {
        self.renderer.set_render_settings(max_iterations, strategy, passes);
      }
      ClientCommand::ColorSettings { palette } => self.renderer.set_color_settings(palette),
      ClientCommand::ThreadSettings { thread_count } => {
        self.renderer.set_thread_count(thread_count);
      }
    }
  }
}

#[derive(Debug)]
pub(crate) struct AppState {
  auth: ServerAuth,
  session: Mutex<ActiveSession>,
  idle: Option<Mutex<IdleTracker>>,
}

impl AppState {
  #[must_use]
  pub(crate) fn new(max_threads: NonZeroU32, auth: ServerAuth, idle_exit_enabled: bool) -> Self {
    Self {
      auth,
      session: Mutex::new(ActiveSession {
        active_client_id: 0,
        expected_size: None,
        renderer: RenderHandle::new(max_threads),
      }),
      idle: idle_exit_enabled
        .then(|| Mutex::new(IdleTracker::new(Instant::now(), SystemTime::now()))),
    }
  }

  #[must_use]
  pub(crate) const fn auth(&self) -> &ServerAuth {
    &self.auth
  }

  pub(crate) fn connect_client(&self) -> (ConnectionGuard<'_>, RenderConfig) {
    if let Some(idle) = &self.idle {
      idle
        .lock()
        .expect("failed to lock idle tracker")
        .on_connect(Instant::now(), SystemTime::now());
    }
    let mut session = self.session.lock().expect("failed to lock active session");
    session.active_client_id += 1;
    session.expected_size = None;
    let client_id = session.active_client_id;
    let config = session.renderer.config();
    drop(session);
    (ConnectionGuard { app_state: self, client_id }, config)
  }

  pub(crate) fn handle_command_if_active(&self, client_id: u64, command: ClientCommand) -> bool {
    let mut session = self.session.lock().expect("failed to lock active session");
    if session.active_client_id != client_id {
      return false;
    }
    session.handle_client_command(command);
    true
  }

  pub(crate) fn snapshot_frame_if_active(
    &self,
    client_id: u64,
    last_idle_render_id: &mut Option<u32>,
  ) -> FramePoll {
    let session = self.session.lock().expect("failed to lock active session");
    if session.active_client_id != client_id {
      return FramePoll::Stale;
    }
    let Some(expected_size) = session.expected_size else {
      return FramePoll::Pending;
    };
    let snapshot = session.renderer.snapshot_frame(expected_size, last_idle_render_id);
    drop(session);
    snapshot.map_or(FramePoll::Pending, |snapshot| FramePoll::Ready { snapshot })
  }

  pub(crate) fn try_touch_activity(&self) -> bool {
    let Some(idle) = &self.idle else {
      return true;
    };
    idle
      .lock()
      .expect("failed to lock idle tracker")
      .try_touch_activity(Instant::now(), SystemTime::now())
  }

  pub(crate) fn poll_idle_shutdown(&self) -> bool {
    let Some(idle) = &self.idle else {
      return false;
    };
    idle.lock().expect("failed to lock idle tracker").poll_tick(Instant::now(), SystemTime::now())
  }

  fn disconnect_client(&self, client_id: u64) {
    {
      let session = self.session.lock().expect("failed to lock active session");
      if session.active_client_id == client_id {
        session.renderer.pause();
      }
    }
    if let Some(idle) = &self.idle {
      idle
        .lock()
        .expect("failed to lock idle tracker")
        .on_disconnect(Instant::now(), SystemTime::now());
    }
  }

  #[cfg(test)]
  pub(crate) fn expected_size_for_test(&self) -> Option<Size<u32>> {
    self.session.lock().expect("lock active session").expected_size
  }

  #[cfg(test)]
  pub(crate) fn force_idle_shutdown_for_test(&self) {
    let idle_mutex = self.idle.as_ref().expect("idle tracker enabled");
    let mut tracker = idle_mutex.lock().expect("lock idle tracker");
    let mut mono = Instant::now();
    let mut wall = SystemTime::now();
    tracker.on_connect(mono, wall);
    tracker.on_disconnect(mono, wall);
    let mut triggered = false;
    for _ in 0..25 {
      mono += IDLE_POLL_INTERVAL;
      wall += IDLE_POLL_INTERVAL;
      if tracker.poll_tick(mono, wall) {
        triggered = true;
        break;
      }
    }
    assert!(triggered, "idle tracker must commit shutdown within grace window");
  }
}

#[derive(Debug)]
#[must_use]
pub(crate) struct ConnectionGuard<'a> {
  app_state: &'a AppState,
  client_id: u64,
}

impl ConnectionGuard<'_> {
  #[must_use]
  pub(crate) const fn client_id(&self) -> u64 {
    self.client_id
  }
}

impl Drop for ConnectionGuard<'_> {
  fn drop(&mut self) {
    self.app_state.disconnect_client(self.client_id);
  }
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
