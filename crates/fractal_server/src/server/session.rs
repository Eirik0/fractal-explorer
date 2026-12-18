use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use fractal_core::Size;
use fractal_engine::render::{FrameCursor, FrameUpdate, RenderConfig};
use fractal_state::wire::{ClientCommand, SequencedClientCommand};
use tokio::sync::Notify;

use super::auth::ServerAuth;
#[cfg(test)]
use super::idle::IDLE_POLL_INTERVAL;
use super::idle::IdleTracker;
use crate::render::{FrameReader, RenderHandle};

#[derive(Debug)]
pub(crate) enum FramePoll {
  Pending { render_active: bool },
  Ready { frame: Box<FrameUpdate> },
  Stale,
}

#[derive(Debug)]
struct ActiveSession {
  active_client_id: u64,
  expected_size: Option<Size<u32>>,
  renderer: RenderHandle,
}

impl ActiveSession {
  fn handle_client_command(&mut self, sequenced: SequencedClientCommand) {
    if let ClientCommand::Resize { size } = sequenced.command {
      self.expected_size = Some(size);
    }
    self.renderer.apply_client_command(sequenced);
  }
}

#[derive(Debug)]
pub(crate) struct AppState {
  auth: ServerAuth,
  frame_reader: FrameReader,
  frame_notify: Arc<Notify>,
  session_notify: Notify,
  session: Mutex<ActiveSession>,
  idle: Option<Mutex<IdleTracker>>,
}

impl AppState {
  #[must_use]
  pub(crate) fn new(max_threads: NonZeroU32, auth: ServerAuth, idle_exit_enabled: bool) -> Self {
    let renderer = RenderHandle::new(max_threads);
    let frame_reader = renderer.frame_reader();
    let frame_notify = Arc::clone(renderer.frame_notify());
    Self {
      auth,
      frame_reader,
      frame_notify,
      session_notify: Notify::new(),
      session: Mutex::new(ActiveSession { active_client_id: 0, expected_size: None, renderer }),
      idle: idle_exit_enabled
        .then(|| Mutex::new(IdleTracker::new(Instant::now(), SystemTime::now()))),
    }
  }

  #[must_use]
  pub(crate) const fn auth(&self) -> &ServerAuth {
    &self.auth
  }

  #[must_use]
  pub(crate) const fn frame_notify(&self) -> &Arc<Notify> {
    &self.frame_notify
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
    let client_id = session.active_client_id;
    session.expected_size = None;
    session.renderer.begin_session(client_id);
    let config = session.renderer.config();
    drop(session);
    self.session_notify.notify_waiters();
    (ConnectionGuard { app_state: self, client_id }, config)
  }

  pub(crate) async fn wait_until_stale(&self, client_id: u64) {
    loop {
      let notified = self.session_notify.notified();
      tokio::pin!(notified);
      notified.as_mut().enable();
      if self.session.lock().expect("failed to lock active session").active_client_id != client_id {
        return;
      }
      notified.await;
    }
  }

  pub(crate) fn handle_command_if_active(
    &self,
    client_id: u64,
    command: SequencedClientCommand,
  ) -> bool {
    let mut session = self.session.lock().expect("failed to lock active session");
    if session.active_client_id != client_id {
      return false;
    }
    session.handle_client_command(command);
    true
  }

  pub(crate) fn poll_frame_if_active(&self, client_id: u64, cursor: &mut FrameCursor) -> FramePoll {
    let expected_size = {
      let session = self.session.lock().expect("failed to lock active session");
      if session.active_client_id != client_id {
        return FramePoll::Stale;
      }
      let Some(expected_size) = session.expected_size else {
        return FramePoll::Pending { render_active: false };
      };
      drop(session);
      expected_size
    };
    let (frame, render_active) = self.frame_reader.poll_frame(client_id, expected_size, cursor);
    frame.map_or(FramePoll::Pending { render_active }, |frame| FramePoll::Ready {
      frame: Box::new(frame),
    })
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
