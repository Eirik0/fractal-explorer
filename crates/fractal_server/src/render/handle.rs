use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use fractal_core::{Palette, Point, Size};
use fractal_engine::fractals::Fractal;
use fractal_engine::render::{
  FrameSnapshot,
  FrameState,
  PassMask,
  RenderCommand,
  RenderConfig,
  RenderStrategy,
};

use super::renderer::{Message, Renderer};

#[derive(Debug)]
#[must_use]
pub(crate) struct RenderHandle {
  config: RenderConfig,
  frame_state: Arc<Mutex<FrameState>>,
  sender: mpsc::Sender<Message>,
  join_handle: Option<thread::JoinHandle<()>>,
}

impl RenderHandle {
  pub(crate) fn new(max_threads: NonZeroU32) -> Self {
    let (sender, receiver) = mpsc::channel();
    let frame_state = Arc::new(Mutex::new(FrameState::new()));
    let config = RenderConfig::new(max_threads);

    let state_clone = Arc::clone(&frame_state);
    let initial_config = config.clone();
    let sender_clone = sender.clone();

    let join_handle = thread::Builder::new()
      .name("Renderer".to_owned())
      .spawn(move || {
        let mut renderer = Renderer::new(initial_config, state_clone, &sender_clone, receiver);
        renderer.run();
      })
      .expect("failed to spawn Renderer thread");

    Self { config, frame_state, sender, join_handle: Some(join_handle) }
  }

  #[must_use]
  pub(crate) fn config(&self) -> RenderConfig {
    self.config.clone()
  }

  pub(crate) fn snapshot_frame(
    &self,
    expected_size: Size<u32>,
    last_idle_render_id: &mut Option<u32>,
  ) -> Option<FrameSnapshot> {
    self
      .frame_state
      .lock()
      .expect("failed to lock frame state")
      .snapshot(expected_size, last_idle_render_id)
  }

  pub(crate) fn pause(&self) {
    self.sender.send(Message::Pause).expect("failed to send pause command");
  }

  pub(crate) fn set_size(&self, size: Size<u32>) {
    self.send_render_command(RenderCommand::SetSize { size });
  }

  pub(crate) fn pan(&self, offset: Point<f64>) {
    self.send_render_command(RenderCommand::Pan { offset });
  }

  pub(crate) fn zoom(&self, center: Point<f64>, delta: f64) {
    self.send_render_command(RenderCommand::Zoom { center, delta });
  }

  pub(crate) fn reset_view(&self) {
    self.send_render_command(RenderCommand::ResetView);
  }

  pub(crate) fn set_fractal_settings(&mut self, fractal: Fractal) {
    self.update_config(|config| config.fractal = fractal);
  }

  pub(crate) fn set_render_settings(
    &mut self,
    max_iterations: u32,
    strategy: RenderStrategy,
    passes: PassMask,
  ) {
    self.update_config(|config| {
      config.max_iterations = max_iterations;
      config.strategy = strategy;
      config.passes = passes;
    });
  }

  pub(crate) fn set_color_settings(&mut self, palette: Palette) {
    let palette = Arc::new(palette);
    self.update_config(|config| config.palette = palette);
  }

  pub(crate) fn set_thread_count(&mut self, thread_count: NonZeroU32) {
    self.update_config(|config| config.set_thread_count(thread_count));
  }

  fn update_config(&mut self, mutate: impl FnOnce(&mut RenderConfig)) {
    mutate(&mut self.config);
    self.send_render_command(RenderCommand::SetConfig { config: self.config.clone() });
  }

  fn send_render_command(&self, command: RenderCommand) {
    self.sender.send(Message::Render { command }).expect("failed to send render command");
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
