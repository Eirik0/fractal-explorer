use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};

use super::config::RenderConfig;
use super::frame::{FrameState, SplitLine};
use super::pass::{FINAL_PASS_INDEX, PASSES};
use super::task::{RenderResult, RenderTask, TaskControl, interrupt};
use super::work::RenderWork;
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::fractals::Fractal;
use crate::palette::Palette;
use crate::safe_image::SafeImage;
use crate::thread_worker::{CompletionHandler, ThreadWorker};

pub const INITIAL_IMAGE_SIZE: Size<u32> = Size::new(800, 600);
const INITIAL_BOUNDS: Rect<f64> = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));

#[derive(Clone, Debug)]
pub enum Command {
  SetSize { size: Size<u32> },
  Pan { offset: Point<f64> },
  Zoom { center: Point<f64>, delta: f64 },
  ResetView,
  SetFractalSettings { fractal: Fractal },
  SetRenderSettings { max_iterations: u32 },
  SetColorSettings { palette: Palette },
  SetThreadCount { thread_count: usize },
}

#[derive(Debug)]
pub enum Message {
  Render { command: Command },
  WorkerAvailable { worker: ThreadWorker<RenderTask>, result: RenderResult },
  Pause,
}

pub struct Renderer {
  config: RenderConfig,
  shared_config: Arc<Mutex<RenderConfig>>,
  image: Arc<SafeImage>,
  frame_state: Arc<Mutex<FrameState>>,
  cartesian_space: CartesianSpace,
  receiver: mpsc::Receiver<Message>,
  available_workers: Vec<ThreadWorker<RenderTask>>,
  active_tasks: HashMap<usize, Arc<TaskControl>>,
}

impl Renderer {
  pub fn new(
    shared_config: Arc<Mutex<RenderConfig>>,
    frame_state: Arc<Mutex<FrameState>>,
    sender: &mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
  ) -> Self {
    let config = shared_config.lock().expect("failed to lock render config").clone();
    let image = frame_state.lock().expect("failed to lock frame state").image();
    let mut available_workers = Vec::with_capacity(config.max_threads());

    for i in 0..config.max_threads() {
      let completion_handler = WorkerCompletionHandler { sender: sender.clone() };
      let worker = ThreadWorker::spawn(i, completion_handler).expect("failed to spawn ThreadWorker");
      available_workers.push(worker);
    }

    let cartesian_space = CartesianSpace::new(image.size(), INITIAL_BOUNDS);

    Self {
      config,
      shared_config,
      image,
      frame_state,
      cartesian_space,
      receiver,
      available_workers,
      active_tasks: HashMap::new(),
    }
  }

  pub fn run(&mut self) {
    while let Ok(message) = self.receiver.recv() {
      match message {
        Message::Render { command } => self.process_request(Some(command)),
        Message::WorkerAvailable { worker, result } => self.handle_worker_result(worker, result),
        Message::Pause => self.process_request(None),
      }
    }
  }

  fn handle_worker_result(&mut self, worker: ThreadWorker<RenderTask>, result: RenderResult) {
    match result {
      RenderResult::Split { left_work, right_work } => {
        let mut split_line = None;
        if let Some(right_work) = right_work {
          assert!(self.active_tasks.len() < self.config.thread_count(), "split exceeded configured thread_count");
          split_line = Some(SplitLine::between(left_work.image.bounds(), right_work.image.bounds()));
          self.start_worker(&worker, left_work);
          let other_worker = self.available_workers.pop().expect("no available worker for split right_work");
          self.start_worker(&other_worker, right_work);
        } else {
          self.start_worker(&worker, left_work);
        }

        self.schedule_splits();
        self
          .frame_state
          .lock()
          .expect("failed to lock frame state")
          .record_split(self.active_tasks.values().cloned(), split_line);
      }
      RenderResult::Complete => {
        let _ = self.active_tasks.remove(&worker.id());
        self.available_workers.push(worker);
        if !self.active_tasks.is_empty() {
          self.schedule_splits();
        }
        self.frame_state.lock().expect("failed to lock frame state").complete_task(self.active_tasks.values().cloned());
      }
      RenderResult::Cancelled => unreachable!("Cancelled results only occur in wait_for_workers"),
    }
  }

  fn schedule_splits(&self) {
    let min_split_samples = PASSES[FINAL_PASS_INDEX].samples_per_pixel();
    let mut splits_in_flight =
      self.active_tasks.values().filter(|task| task.interrupt_flag.load(Ordering::Relaxed) == interrupt::SPLIT).count();

    while self.active_tasks.len() + splits_in_flight < self.config.thread_count() {
      let Some(slowest_task) = self
        .active_tasks
        .values()
        .filter(|task| {
          task.can_split
            && task.interrupt_flag.load(Ordering::Relaxed) == interrupt::NONE
            && task.samples_remaining.load(Ordering::Relaxed) > min_split_samples
        })
        .max_by_key(|task| task.samples_remaining.load(Ordering::Relaxed))
      else {
        break;
      };
      // It doesn't matter if the work completes before the task is interrupted because we recreate the flag in start_worker
      slowest_task.interrupt_flag.store(interrupt::SPLIT, Ordering::SeqCst);
      splits_in_flight += 1;
    }
  }

  fn process_request(&mut self, initial_command: Option<Command>) {
    for task in self.active_tasks.values() {
      task.interrupt_flag.store(interrupt::CANCEL, Ordering::SeqCst);
    }
    let messages = self.wait_for_workers();
    self.active_tasks.clear();

    let mut should_render = initial_command.map(|c| self.apply_command(c)).is_some();

    for message in messages {
      match message {
        Message::Render { command } => {
          self.apply_command(command);
          should_render = true;
        }
        Message::Pause => should_render = false,
        Message::WorkerAvailable { .. } => unreachable!("wait_for_workers does not return WorkerAvailable messages"),
      }
    }

    self.shared_config.lock().expect("failed to lock render config").clone_from(&self.config);

    if should_render {
      self.render();
    } else {
      self.frame_state.lock().expect("failed to lock frame state").pause(Arc::clone(&self.image));
    }
  }

  fn apply_command(&mut self, command: Command) {
    match command {
      Command::SetSize { size } => {
        if self.image.size() != size {
          self.image = Arc::new(SafeImage::new(size));
        }
        self.cartesian_space.set_image_size(size);
      }
      Command::Pan { offset } => self.cartesian_space.translate(Point::new(-offset.x, -offset.y)),
      Command::Zoom { center, delta } => {
        // A delta of 100 is typical for scrolling down.
        let zoom_factor = -delta * 0.001;
        self.cartesian_space.zoom(center, zoom_factor);
      }
      Command::ResetView => self.cartesian_space.set_bounds(INITIAL_BOUNDS),
      Command::SetFractalSettings { fractal } => self.config.fractal = fractal,
      Command::SetRenderSettings { max_iterations } => self.config.max_iterations = max_iterations,
      Command::SetColorSettings { palette } => self.config.palette = Arc::new(palette),
      Command::SetThreadCount { thread_count } => self.config.set_thread_count(thread_count),
    }
  }

  /// Blocks until all workers are available, collecting any other messages received in the meantime.
  fn wait_for_workers(&mut self) -> Vec<Message> {
    let mut messages = Vec::new();
    while self.available_workers.len() < self.config.max_threads() {
      let message = self.receiver.recv().expect("failed to receive message");
      match message {
        Message::WorkerAvailable { worker, result: _ } => self.available_workers.push(worker),
        _ => messages.push(message),
      }
    }
    messages
  }

  fn render(&mut self) {
    let mut sub_images = vec![self.image.as_view()];
    let mut initial_splits = Vec::with_capacity(self.config.thread_count().saturating_sub(1));

    // Keep splitting the largest image until there is an image for each active thread.
    while sub_images.len() < self.config.thread_count() {
      let (index, _) =
        sub_images.iter().enumerate().max_by_key(|(_, img)| img.bounds().size.area()).expect("images vector is empty");
      if sub_images[index].bounds().size.area() <= 1 {
        break;
      }
      let image = sub_images.remove(index);
      let (left, right) = if image.is_landscape() { image.split_vertically() } else { image.split_horizontally() };
      initial_splits.push(SplitLine::between(left.bounds(), right.bounds()));
      sub_images.push(left);
      sub_images.push(right);
    }

    for sub_image in sub_images {
      let worker = self.available_workers.pop().expect("no available worker");
      self.start_worker(&worker, RenderWork::new(sub_image, Point::new(0, 0), 0));
    }

    self.frame_state.lock().expect("failed to lock frame state").start_render(
      Arc::clone(&self.image),
      self.active_tasks.values().cloned(),
      initial_splits,
    );
  }

  fn start_worker(&mut self, worker: &ThreadWorker<RenderTask>, work: RenderWork) {
    let can_split = work.image.bounds().size.area() > 1;
    let control = Arc::new(TaskControl::new(work.count_remaining_samples(), can_split));
    let task =
      RenderTask { config: self.config.clone(), work, cartesian_space: self.cartesian_space, control: Arc::clone(&control) };

    worker.work_on(task).expect("failed to work on task");
    let _ = self.active_tasks.insert(worker.id(), control);
  }
}

#[derive(Debug)]
struct WorkerCompletionHandler {
  sender: mpsc::Sender<Message>,
}

impl CompletionHandler<RenderTask> for WorkerCompletionHandler {
  fn on_complete(&self, worker: &ThreadWorker<RenderTask>, result: RenderResult) {
    self
      .sender
      .send(Message::WorkerAvailable { worker: worker.clone(), result })
      .expect("failed to send worker available message");
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn test_renderer(max_threads: usize, thread_count: usize) -> Renderer {
    let (sender, receiver) = mpsc::channel();
    let image = Arc::new(SafeImage::new(Size::new(16, 16)));
    let mut config = RenderConfig::new(max_threads);
    config.set_thread_count(thread_count);
    let shared_config = Arc::new(Mutex::new(config));
    let frame_state = Arc::new(Mutex::new(FrameState::new(image)));
    Renderer::new(shared_config, frame_state, &sender, receiver)
  }

  #[test]
  fn test_thread_count_clamping() {
    let mut renderer = test_renderer(4, 3);

    assert_eq!(renderer.config.max_threads(), 4);
    assert_eq!(renderer.config.thread_count(), 3);

    renderer.apply_command(Command::SetThreadCount { thread_count: 2 });
    assert_eq!(renderer.config.thread_count(), 2);

    renderer.apply_command(Command::SetThreadCount { thread_count: 0 });
    assert_eq!(renderer.config.thread_count(), 1);

    renderer.apply_command(Command::SetThreadCount { thread_count: 99 });
    assert_eq!(renderer.config.thread_count(), 4);
  }

  #[test]
  fn test_schedule_splits_skips_already_splitting_tasks_and_respects_thread_cap() {
    let mut renderer = test_renderer(4, 4);

    let control_0 = Arc::new(TaskControl::new(1_000, true));
    let control_1 = Arc::new(TaskControl::new(500, true));
    let _ = renderer.active_tasks.insert(0, Arc::clone(&control_0));
    let _ = renderer.active_tasks.insert(1, Arc::clone(&control_1));

    renderer.schedule_splits();
    assert_eq!(control_0.interrupt_flag.load(Ordering::Relaxed), interrupt::SPLIT);
    assert_eq!(control_1.interrupt_flag.load(Ordering::Relaxed), interrupt::SPLIT);

    let control_2 = Arc::new(TaskControl::new(9_000, true));
    let _ = renderer.active_tasks.insert(2, Arc::clone(&control_2));
    renderer.schedule_splits();
    assert_eq!(control_2.interrupt_flag.load(Ordering::Relaxed), interrupt::NONE);
  }

  #[test]
  fn test_schedule_splits_ignores_single_pixel_and_final_pixel_tasks() {
    let mut renderer = test_renderer(4, 4);

    let single_pixel = Arc::new(TaskControl::new(10_000, false));
    let final_pixel = Arc::new(TaskControl::new(PASSES[FINAL_PASS_INDEX].samples_per_pixel(), true));
    let _ = renderer.active_tasks.insert(0, Arc::clone(&single_pixel));
    let _ = renderer.active_tasks.insert(1, Arc::clone(&final_pixel));

    renderer.schedule_splits();
    assert_eq!(single_pixel.interrupt_flag.load(Ordering::Relaxed), interrupt::NONE);
    assert_eq!(final_pixel.interrupt_flag.load(Ordering::Relaxed), interrupt::NONE);
  }

  #[test]
  fn test_render_publishes_initial_splits_and_pause_clears_state() {
    let mut renderer = test_renderer(4, 4);
    let mut last_idle = u64::MAX;

    renderer.render();
    let active_snapshot = renderer.frame_state.lock().expect("lock frame state").snapshot(&mut last_idle).expect("snapshot");
    assert_eq!(active_snapshot.render_id, 1);
    assert_eq!(active_snapshot.splits.len(), 3);

    renderer.process_request(None);
    let paused_snapshot = renderer.frame_state.lock().expect("lock frame state").snapshot(&mut last_idle).expect("snapshot");
    assert_eq!(paused_snapshot.cursors, []);
    assert_eq!(paused_snapshot.splits, []);
    assert!(renderer.frame_state.lock().expect("lock frame state").snapshot(&mut last_idle).is_none());
  }
}
