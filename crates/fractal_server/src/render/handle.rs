use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use fractal_core::Size;
use fractal_engine::render::{FrameCursor, FrameUpdate, RenderCommand, RenderConfig};
use fractal_state::wire::{ClientCommand, SequencedClientCommand};
use tokio::sync::Notify;

use super::renderer::{Message, Renderer, SharedFrameState};

#[derive(Clone, Debug)]
pub(crate) struct FrameReader {
  frame_state: Arc<Mutex<SharedFrameState>>,
}

impl FrameReader {
  /// Drains `SafeImage`'s compact dirty-tile bitmask (`<= 1 KiB`) and captures frame metadata +
  /// `Arc<SafeImage>` under `Mutex<SharedFrameState>` after verifying `applied_client_id`,
  /// keeping all multi-megabyte pixel reads (`encode_frame`) lock-free outside the mutex.
  pub(crate) fn poll_frame(
    &self,
    client_id: u64,
    expected_size: Size<u32>,
    cursor: &mut FrameCursor,
  ) -> (Option<FrameUpdate>, bool) {
    let shared = self.frame_state.lock().expect("failed to lock frame state");
    if shared.applied_client_id != client_id {
      return (None, false);
    }
    let frame = cursor.poll(&shared.frame_state, expected_size);
    let render_active = shared.frame_state.has_active_render();
    drop(shared);
    (frame, render_active)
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
    let frame_notify = Arc::new(Notify::new());
    let config = RenderConfig::new(max_threads);

    let state_clone = Arc::clone(&frame_state);
    let notify_clone = Arc::clone(&frame_notify);
    let initial_config = config.clone();
    let sender_clone = sender.clone();

    let join_handle = thread::Builder::new()
      .name("Renderer".to_owned())
      .spawn(move || {
        let mut renderer =
          Renderer::new(initial_config, state_clone, notify_clone, &sender_clone, receiver);
        renderer.run();
      })
      .expect("failed to spawn Renderer thread");

    Self {
      config,
      frame_reader: FrameReader { frame_state },
      frame_notify,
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
    let render_command = match command {
      ClientCommand::Resize { size } => RenderCommand::SetSize { size },
      ClientCommand::Pan { offset } => RenderCommand::Pan { offset },
      ClientCommand::Zoom { center, delta } => RenderCommand::Zoom { center, delta },
      ClientCommand::ResetView => RenderCommand::ResetView,
      ClientCommand::FractalSettings { fractal } => {
        self.config.fractal = fractal;
        RenderCommand::SetConfig { config: self.config.clone() }
      }
      ClientCommand::RenderSettings { max_iterations, strategy, passes } => {
        self.config.max_iterations = max_iterations;
        self.config.strategy = strategy;
        self.config.passes = passes;
        RenderCommand::SetConfig { config: self.config.clone() }
      }
      ClientCommand::ColorSettings { palette } => {
        self.config.palette = Arc::new(palette);
        RenderCommand::SetConfig { config: self.config.clone() }
      }
      ClientCommand::ThreadSettings { thread_count } => {
        self.config.set_thread_count(thread_count);
        RenderCommand::SetConfig { config: self.config.clone() }
      }
    };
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
