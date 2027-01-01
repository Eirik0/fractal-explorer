use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use fractal_core::Size;
use fractal_engine::render::{FrameCursor, FrameUpdate, FrameWakeLatch, RenderConfig};
use fractal_state::wire::SequencedClientCommand;
use tokio::sync::Notify;

use super::renderer::{FrameSignal, Message, Renderer, SharedFrameState};

#[derive(Clone, Debug)]
pub(crate) struct FrameReader {
  frame_state: Arc<Mutex<SharedFrameState>>,
  wake_latch: Arc<FrameWakeLatch>,
}

impl FrameReader {
  /// Drains `SafeImage`'s compact dirty-tile bitmask (`<= 1 KiB`) and captures frame metadata +
  /// `Arc<SafeImage>` under `Mutex<SharedFrameState>` after verifying `applied_client_id`,
  /// arming or disarming `wake_latch` strictly for the active session so a superseded tab can
  /// never disarm an active session's wake latch. When `skip_render_id` matches the active render,
  /// polling is skipped so steady-state refinement stays `1`-in-flight while a newer `render_id`
  /// may preempt immediately.
  ///
  /// Callers must call `frame_notify.notified().enable()` strictly before `poll_frame`.
  pub(crate) fn poll_frame(
    &self,
    client_id: u64,
    expected_size: Size<u32>,
    cursor: &mut FrameCursor,
    skip_render_id: Option<u32>,
  ) -> Option<Box<FrameUpdate>> {
    let mut shared = self.frame_state.lock().expect("failed to lock frame state");
    if shared.applied_client_id != client_id {
      return None;
    }
    if skip_render_id == Some(shared.frame_state.render_id()) {
      return None;
    }
    let frame = cursor.poll_with_wake(&mut shared.frame_state, expected_size, &self.wake_latch);
    drop(shared);
    frame.map(Box::new)
  }
}

#[derive(Debug)]
#[must_use]
pub(crate) struct RenderHandle {
  config: RenderConfig,
  frame_reader: FrameReader,
  frame_notify: Arc<Notify>,
  sender: mpsc::Sender<Message>,
  join_handle: Option<thread::JoinHandle<()>>,
}

impl RenderHandle {
  pub(crate) fn new(max_threads: NonZeroU32) -> Self {
    let (sender, receiver) = mpsc::channel();
    let frame_state = Arc::new(Mutex::new(SharedFrameState::new()));
    let signal = FrameSignal::new();
    let config = RenderConfig::new(max_threads);

    let state_clone = Arc::clone(&frame_state);
    let signal_clone = signal.clone();
    let initial_config = config.clone();
    let sender_clone = sender.clone();

    let join_handle = thread::Builder::new()
      .name("Renderer".to_owned())
      .spawn(move || {
        let mut renderer =
          Renderer::new(initial_config, state_clone, signal_clone, &sender_clone, receiver);
        renderer.run();
      })
      .expect("failed to spawn Renderer thread");

    Self {
      config,
      frame_reader: FrameReader { frame_state, wake_latch: signal.latch },
      frame_notify: signal.notify,
      sender,
      join_handle: Some(join_handle),
    }
  }

  #[must_use]
  pub(crate) fn config(&self) -> RenderConfig {
    self.config.clone()
  }

  #[must_use]
  pub(crate) const fn frame_notify(&self) -> &Arc<Notify> {
    &self.frame_notify
  }

  #[must_use]
  pub(crate) fn frame_reader(&self) -> FrameReader {
    self.frame_reader.clone()
  }

  pub(crate) fn begin_session(&self, client_id: u64) {
    self
      .sender
      .send(Message::BeginSession { client_id })
      .expect("failed to send begin session command");
  }

  pub(crate) fn pause(&self) {
    self.sender.send(Message::Pause).expect("failed to send pause command");
  }

  pub(crate) fn apply_client_command(&mut self, sequenced: SequencedClientCommand) {
    let SequencedClientCommand { seq, command } = sequenced;
    let render_command = command.into_render_command(&mut self.config);
    self
      .sender
      .send(Message::Render { seq, command: render_command })
      .expect("failed to send render command");
  }
}

impl Drop for RenderHandle {
  fn drop(&mut self) {
    drop(self.sender.send(Message::Shutdown));
    if let Some(join_handle) = self.join_handle.take() {
      drop(join_handle.join());
    }
  }
}

#[cfg(test)]
#[path = "handle_test.rs"]
mod tests;
