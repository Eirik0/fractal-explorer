use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use super::config::RenderConfig;
use super::renderer::{Command, INITIAL_IMAGE_SIZE, Message, Renderer};
use crate::cartesian_space::{Point, Size};
use crate::fractals::Fractal;
use crate::palette::Palette;
use crate::safe_image::SafeImage;

pub struct RenderHandle {
  image: Arc<Mutex<Arc<SafeImage>>>,
  config: Arc<Mutex<RenderConfig>>,
  render_state: Arc<AtomicU64>,
  sender: mpsc::Sender<Message>,
}

impl RenderHandle {
  pub fn new(max_threads: usize) -> Self {
    let (sender, receiver) = mpsc::channel();
    let image = Arc::new(Mutex::new(Arc::new(SafeImage::new(INITIAL_IMAGE_SIZE))));
    let initial_config = RenderConfig::new(max_threads);
    let config = Arc::new(Mutex::new(initial_config.clone()));
    let render_state = Arc::new(AtomicU64::new(0));

    let image_clone = Arc::clone(&image);
    let config_clone = Arc::clone(&config);
    let state_clone = Arc::clone(&render_state);
    let sender_clone = sender.clone();

    let _ = thread::spawn(move || {
      let mut renderer = Renderer::new(initial_config, config_clone, image_clone, state_clone, &sender_clone, receiver);
      renderer.run();
    });

    Self { image, config, render_state, sender }
  }

  pub fn image(&self) -> Arc<SafeImage> {
    self.image.lock().expect("failed to lock image buffer").clone()
  }

  pub fn config(&self) -> RenderConfig {
    self.config.lock().expect("failed to lock render config").clone()
  }

  pub fn render_state(&self) -> u64 {
    self.render_state.load(Ordering::Acquire)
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

  pub fn set_render_indicator(&self, enabled: bool) {
    self.send_render_command(Command::SetRenderIndicator { enabled });
  }

  fn send_render_command(&self, command: Command) {
    self.sender.send(Message::Render { command }).expect("failed to send render command");
  }
}
