use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use super::renderer::{Command, INITIAL_IMAGE_SIZE, Message, Renderer};
use crate::cartesian_space::{Point, Size};
use crate::fractals::Fractal;
use crate::palette::Palette;
use crate::safe_image::SafeImage;

pub struct RenderHandle {
  image: Arc<Mutex<Arc<SafeImage>>>,
  sender: mpsc::Sender<Message>,
}

impl RenderHandle {
  pub fn new(max_threads: usize, thread_count: usize) -> Self {
    let (sender, receiver) = mpsc::channel();
    let image = Arc::new(Mutex::new(Arc::new(SafeImage::new(INITIAL_IMAGE_SIZE))));

    let image_clone = image.clone();
    let sender_clone = sender.clone();

    let _ = thread::spawn(move || {
      let mut renderer = Renderer::new(max_threads, thread_count, image_clone, &sender_clone, receiver);
      renderer.run();
    });

    Self { image, sender }
  }

  pub fn image(&self) -> Arc<SafeImage> {
    self.image.lock().expect("failed to lock image buffer").clone()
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
