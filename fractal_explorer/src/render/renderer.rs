use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};

use super::config::{RenderConfig, RenderStrategy};
use super::frame::{FrameState, SplitLine};
use super::pass::{FINAL_PASS_INDEX, PASSES};
use super::task::{RenderResult, RenderTask, RenderWork, TaskControl, interrupt};
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::fractals::Fractal;
use crate::palette::Palette;
use crate::safe_image::SafeImage;
use crate::thread_worker::{CompletionHandler, ThreadWorker};

const INITIAL_BOUNDS: Rect<f64> = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));

#[derive(Clone, Debug)]
pub enum Command {
  SetSize { size: Size<u32> },
  Pan { offset: Point<f64> },
  Zoom { center: Point<f64>, delta: f64 },
  ResetView,
  SetFractalSettings { fractal: Fractal },
  SetRenderSettings { max_iterations: u32, strategy: RenderStrategy },
  SetColorSettings { palette: Palette },
  SetThreadCount { thread_count: usize },
}

#[derive(Debug)]
pub enum Message {
  Render { command: Command },
  WorkerAvailable { worker_id: usize, result: RenderResult },
  Pause,
  Shutdown,
}

#[derive(Debug)]
struct ViewportState {
  image: Arc<SafeImage>,
  cartesian_space: CartesianSpace,
}

#[derive(Debug)]
pub struct Renderer {
  config: RenderConfig,
  shared_config: Arc<Mutex<RenderConfig>>,
  viewport: Option<ViewportState>,
  frame_state: Arc<Mutex<FrameState>>,
  has_valid_render: bool,
  workers: Box<[ThreadWorker<RenderTask>]>,
  receiver: mpsc::Receiver<Message>,
  available_workers: Vec<usize>,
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
    let max_threads = config.max_threads();
    let workers = (0..max_threads)
      .map(|id| {
        let completion_handler = WorkerCompletionHandler { sender: sender.clone() };
        ThreadWorker::spawn(id, completion_handler).expect("failed to spawn ThreadWorker")
      })
      .collect::<Vec<_>>()
      .into_boxed_slice();
    let available_workers = (0..max_threads).collect();

    Self {
      config,
      shared_config,
      viewport: None,
      frame_state,
      has_valid_render: false,
      workers,
      receiver,
      available_workers,
      active_tasks: HashMap::new(),
    }
  }

  pub fn run(&mut self) {
    while let Ok(message) = self.receiver.recv() {
      let flow = match message {
        Message::Render { command } => self.handle_command(command),
        Message::WorkerAvailable { worker_id, result } => {
          self.handle_worker_result(worker_id, result);
          ControlFlow::Continue(())
        }
        Message::Pause => self.handle_pause(),
        Message::Shutdown => {
          let _ = self.cancel_and_drain_workers();
          ControlFlow::Break(())
        }
      };
      if flow.is_break() {
        break;
      }
    }
  }

  fn handle_worker_result(&mut self, worker_id: usize, result: RenderResult) {
    match result {
      RenderResult::Split { split } => {
        let left_bounds = split.left_work.image().bounds();
        self.start_worker(worker_id, split.left_work);
        let split_line = split.right_work.map(|right_work| {
          assert!(self.active_tasks.len() < self.config.thread_count(), "split exceeded configured thread_count");
          let split_seam = SplitLine::between(left_bounds, right_work.image().bounds());
          let other_worker_id = self.available_workers.pop().expect("no available worker for split right_work");
          self.start_worker(other_worker_id, right_work);
          split_seam
        });

        self.schedule_splits();
        self
          .frame_state
          .lock()
          .expect("failed to lock frame state")
          .record_split(self.active_tasks.values().cloned(), split_line);
      }
      RenderResult::Complete => {
        let _ = self.active_tasks.remove(&worker_id);
        self.available_workers.push(worker_id);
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

  fn handle_command(&mut self, command: Command) -> ControlFlow<()> {
    let changed = self.apply_command(command);
    if !changed && (self.has_valid_render || self.viewport.is_none()) {
      return ControlFlow::Continue(());
    }
    self.drain_and_finish(true)
  }

  fn handle_pause(&mut self) -> ControlFlow<()> {
    if self.active_tasks.is_empty() {
      return ControlFlow::Continue(());
    }
    self.drain_and_finish(false)
  }

  fn drain_and_finish(&mut self, mut should_render: bool) -> ControlFlow<()> {
    for message in self.cancel_and_drain_workers() {
      match message {
        Message::Render { command } => {
          let _ = self.apply_command(command);
          should_render = true;
        }
        Message::Pause => should_render = false,
        Message::Shutdown => return ControlFlow::Break(()),
        Message::WorkerAvailable { .. } => unreachable!("wait_for_workers does not return WorkerAvailable messages"),
      }
    }

    self.shared_config.lock().expect("failed to lock render config").clone_from(&self.config);

    if !should_render {
      self.has_valid_render = false;
      self.frame_state.lock().expect("failed to lock frame state").abort_render();
    } else if self.viewport.is_some() {
      self.render();
    }
    ControlFlow::Continue(())
  }

  fn cancel_and_drain_workers(&mut self) -> Vec<Message> {
    for task in self.active_tasks.values() {
      task.interrupt_flag.store(interrupt::CANCEL, Ordering::SeqCst);
    }
    let messages = self.wait_for_workers();
    self.active_tasks.clear();
    messages
  }

  fn apply_command(&mut self, command: Command) -> bool {
    match command {
      Command::SetSize { size } => {
        if let Some(viewport) = &mut self.viewport {
          if viewport.image.size() == size {
            return false;
          }
          viewport.image = Arc::new(SafeImage::new(size));
          viewport.cartesian_space.set_image_size(size);
        } else {
          self.viewport = Some(ViewportState {
            image: Arc::new(SafeImage::new(size)),
            cartesian_space: CartesianSpace::new(size, INITIAL_BOUNDS),
          });
        }
        true
      }
      Command::Pan { offset } => {
        let Some(viewport) = &mut self.viewport else {
          return false;
        };
        let before = viewport.cartesian_space;
        viewport.cartesian_space.translate(Point::new(-offset.x, -offset.y));
        viewport.cartesian_space != before
      }
      Command::Zoom { center, delta } => {
        let Some(viewport) = &mut self.viewport else {
          return false;
        };
        let before = viewport.cartesian_space;
        // A delta of 100 is typical for scrolling down.
        let zoom_factor = -delta * 0.001;
        viewport.cartesian_space.zoom(center, zoom_factor);
        viewport.cartesian_space != before
      }
      Command::ResetView => {
        let Some(viewport) = &mut self.viewport else {
          return false;
        };
        let before = viewport.cartesian_space;
        viewport.cartesian_space.set_bounds(INITIAL_BOUNDS);
        viewport.cartesian_space != before
      }
      Command::SetFractalSettings { fractal } => {
        self.config.fractal = fractal;
        true
      }
      Command::SetRenderSettings { max_iterations, strategy } => {
        self.config.max_iterations = max_iterations;
        self.config.strategy = strategy;
        true
      }
      Command::SetColorSettings { palette } => {
        self.config.palette = Arc::new(palette);
        true
      }
      Command::SetThreadCount { thread_count } => {
        self.config.set_thread_count(thread_count);
        true
      }
    }
  }

  /// Blocks until all workers are available, collecting any other messages received in the meantime.
  fn wait_for_workers(&mut self) -> Vec<Message> {
    let mut messages = Vec::new();
    while self.available_workers.len() < self.config.max_threads() {
      let message = self.receiver.recv().expect("failed to receive message");
      match message {
        Message::WorkerAvailable { worker_id, result: _ } => self.available_workers.push(worker_id),
        _ => messages.push(message),
      }
    }
    messages
  }

  fn render(&mut self) {
    let image = Arc::clone(&self.viewport.as_ref().expect("render requires initialized viewport").image);
    let mut sub_images = vec![image.as_view()];
    let mut initial_splits = Vec::with_capacity(self.config.thread_count().saturating_sub(1));

    // Keep splitting the largest image until there is an image for each active thread.
    while sub_images.len() < self.config.thread_count() {
      let (index, _) =
        sub_images.iter().enumerate().max_by_key(|(_, img)| img.bounds().size.area()).expect("images vector is empty");
      if sub_images[index].bounds().size.area() <= 1 {
        break;
      }
      let sub_image = sub_images.remove(index);
      let (left, right) = if sub_image.is_landscape() { sub_image.split_vertically() } else { sub_image.split_horizontally() };
      initial_splits.push(SplitLine::between(left.bounds(), right.bounds()));
      sub_images.push(left);
      sub_images.push(right);
    }

    for sub_image in sub_images {
      let worker_id = self.available_workers.pop().expect("no available worker");
      self.start_worker(worker_id, RenderWork::new(sub_image, self.config.strategy));
    }

    self.has_valid_render = true;
    self.frame_state.lock().expect("failed to lock frame state").start_render(
      image,
      self.active_tasks.values().cloned(),
      initial_splits,
    );
  }

  fn start_worker(&mut self, worker_id: usize, work: RenderWork) {
    let cartesian_space = self.viewport.as_ref().expect("worker task requires initialized viewport").cartesian_space;
    let can_split = work.image().bounds().size.area() > 1;
    let control = Arc::new(TaskControl::new(work.count_remaining_samples(), can_split));
    let task = RenderTask { config: self.config.clone(), work, cartesian_space, control: Arc::clone(&control) };

    self.workers[worker_id].work_on(task).expect("failed to work on task");
    let _ = self.active_tasks.insert(worker_id, control);
  }
}

#[derive(Debug)]
struct WorkerCompletionHandler {
  sender: mpsc::Sender<Message>,
}

impl CompletionHandler<RenderTask> for WorkerCompletionHandler {
  fn on_complete(&self, worker_id: usize, result: RenderResult) {
    self.sender.send(Message::WorkerAvailable { worker_id, result }).expect("failed to send worker available message");
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn test_renderer(max_threads: usize, thread_count: usize) -> Renderer {
    let (sender, receiver) = mpsc::channel();
    let mut config = RenderConfig::new(max_threads);
    config.set_thread_count(thread_count);
    let shared_config = Arc::new(Mutex::new(config));
    let frame_state = Arc::new(Mutex::new(FrameState::new()));
    let mut renderer = Renderer::new(shared_config, frame_state, &sender, receiver);
    let _ = renderer.apply_command(Command::SetSize { size: Size::new(16, 16) });
    renderer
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
  fn test_render_publishes_initial_splits_and_abort_restarts_on_reconnect_resize() {
    let mut renderer = test_renderer(4, 4);
    let size = Size::new(16, 16);
    let mut last_idle = None;

    renderer.render();
    let active_snapshot =
      renderer.frame_state.lock().expect("lock frame state").snapshot(size, &mut last_idle).expect("snapshot");
    assert_eq!(active_snapshot.render_id, 1);
    assert_eq!(active_snapshot.splits.len(), 3);

    assert!(renderer.handle_pause().is_continue());
    assert!(renderer.frame_state.lock().expect("lock frame state").snapshot(size, &mut last_idle).is_none());

    assert!(renderer.handle_command(Command::SetSize { size }).is_continue());
    let restarted = renderer.frame_state.lock().expect("lock frame state").snapshot(size, &mut last_idle).expect("restarted");
    assert_eq!(restarted.render_id, 2);
    assert!(renderer.handle_pause().is_continue());
  }

  #[test]
  fn test_idle_pause_and_reachable_noop_commands_preserve_render() {
    let mut renderer = test_renderer(2, 2);
    let size = Size::new(16, 16);
    let mut last_idle = None;

    assert!(renderer.handle_command(Command::SetSize { size }).is_continue());
    assert!(renderer.handle_command(Command::ResetView).is_continue());
    assert!(renderer.handle_command(Command::SetSize { size }).is_continue());
    assert_eq!(
      renderer.frame_state.lock().expect("lock frame state").snapshot(size, &mut last_idle).expect("snapshot").render_id,
      1
    );

    let _ = renderer.cancel_and_drain_workers();
    renderer.frame_state.lock().expect("lock frame state").complete_task([]);
    assert_eq!(
      renderer.frame_state.lock().expect("lock frame state").snapshot(size, &mut last_idle).expect("idle snapshot").render_id,
      1
    );

    assert!(renderer.handle_pause().is_continue());
    assert!(renderer.handle_command(Command::SetSize { size }).is_continue());

    let mut refreshed_client_last_idle = None;
    let refreshed = renderer
      .frame_state
      .lock()
      .expect("lock frame state")
      .snapshot(size, &mut refreshed_client_last_idle)
      .expect("refreshed client reuses completed render");
    assert_eq!(refreshed.render_id, 1);

    for _ in 0..60 {
      let _ = renderer.apply_command(Command::Zoom { center: Point::new(4.0, 4.0), delta: -500.0 });
    }
    assert!(!renderer.apply_command(Command::Zoom { center: Point::new(4.0, 4.0), delta: -500.0 }));
    assert!(!renderer.apply_command(Command::Pan { offset: Point::new(1.0, 1.0) }));
  }
}
