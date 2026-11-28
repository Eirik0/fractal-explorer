use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use super::config::RenderConfig;
use super::frame::{FrameSnapshot, FrameState};
use super::renderer::{Command, INITIAL_IMAGE_SIZE, Message, Renderer};
use crate::cartesian_space::{Point, Size};
use crate::fractals::Fractal;
use crate::palette::Palette;
use crate::safe_image::SafeImage;

#[derive(Debug)]
pub struct RenderHandle {
  frame_state: Arc<Mutex<FrameState>>,
  config: Arc<Mutex<RenderConfig>>,
  sender: mpsc::Sender<Message>,
}

impl RenderHandle {
  pub fn new(max_threads: usize) -> Self {
    let (sender, receiver) = mpsc::channel();
    let frame_state = Arc::new(Mutex::new(FrameState::new(Arc::new(SafeImage::new(INITIAL_IMAGE_SIZE)))));
    let config = Arc::new(Mutex::new(RenderConfig::new(max_threads)));

    let state_clone = Arc::clone(&frame_state);
    let config_clone = Arc::clone(&config);
    let sender_clone = sender.clone();

    let _ = thread::spawn(move || {
      let mut renderer = Renderer::new(config_clone, state_clone, &sender_clone, receiver);
      renderer.run();
    });

    Self { frame_state, config, sender }
  }

  pub fn config(&self) -> RenderConfig {
    self.config.lock().expect("failed to lock render config").clone()
  }

  pub fn snapshot_frame(&self, last_idle_generation: &mut u64) -> Option<FrameSnapshot> {
    self.frame_state.lock().expect("failed to lock frame state").snapshot(last_idle_generation)
  }

  pub fn pause(&self) {
    self.sender.send(Message::Pause).expect("failed to send pause command");
  }

  pub fn set_size(&self, size: Size<u32>) {
    self.send_render_command(Command::SetSize { size });
  }

  pub fn pan(&self, offset: Point<f64>) {
    self.send_render_command(Command::Pan { offset });
  }

  pub fn zoom(&self, center: Point<f64>, delta: f64) {
    self.send_render_command(Command::Zoom { center, delta });
  }

  pub fn reset_view(&self) {
    self.send_render_command(Command::ResetView);
  }

  pub fn set_fractal_settings(&self, fractal: Fractal) {
    self.send_render_command(Command::SetFractalSettings { fractal });
  }

  pub fn set_render_settings(&self, max_iterations: u32) {
    self.send_render_command(Command::SetRenderSettings { max_iterations });
  }

  pub fn set_color_settings(&self, palette: Palette) {
    self.send_render_command(Command::SetColorSettings { palette });
  }

  pub fn set_thread_count(&self, thread_count: usize) {
    self.send_render_command(Command::SetThreadCount { thread_count });
  }

  fn send_render_command(&self, command: Command) {
    self.sender.send(Message::Render { command }).expect("failed to send render command");
  }
}
