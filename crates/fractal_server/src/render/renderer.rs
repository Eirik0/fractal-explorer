use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, mpsc};

use fractal_engine::render::{
  FrameState,
  PendingBatch,
  RenderCommand,
  RenderConfig,
  RenderCoordinator,
  RenderResult,
  RenderTask,
  WorkerAssignment,
};

use crate::thread_worker::{CompletionHandler, Task, ThreadWorker};

impl Task for RenderTask {
  type Output = RenderResult;

  fn run(self) -> Self::Output {
    Self::run(self)
  }
}

#[derive(Debug)]
pub(super) enum Message {
  Render { command: RenderCommand },
  WorkerAvailable { worker_id: usize, result: RenderResult },
  Pause,
  Shutdown,
}

#[derive(Debug)]
pub(super) struct Renderer {
  coordinator: RenderCoordinator,
  frame_state: Arc<Mutex<FrameState>>,
  // RFC-1857 drop order: join `workers` before dropping `receiver`.
  workers: Box<[ThreadWorker<RenderTask>]>,
  receiver: mpsc::Receiver<Message>,
}

impl Renderer {
  pub(super) fn new(
    config: RenderConfig,
    frame_state: Arc<Mutex<FrameState>>,
    sender: &mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
  ) -> Self {
    let max_threads = usize::try_from(config.max_threads().get()).expect("u32 fits in usize");
    let workers = (0..max_threads)
      .map(|id| {
        let completion_handler = WorkerCompletionHandler { sender: sender.clone() };
        ThreadWorker::spawn(id, completion_handler).expect("failed to spawn ThreadWorker")
      })
      .collect::<Vec<_>>()
      .into_boxed_slice();

    Self { coordinator: RenderCoordinator::new(config), frame_state, workers, receiver }
  }

  pub(super) fn run(&mut self) {
    while let Ok(message) = self.receiver.recv() {
      let flow = match message {
        Message::Render { command } => self.handle_command(command),
        Message::WorkerAvailable { worker_id, result } => {
          self.handle_worker_result(worker_id, result);
          ControlFlow::Continue(())
        }
        Message::Pause => self.handle_pause(),
        Message::Shutdown => {
          self.coordinator.cancel_active_workers();
          drop(self.wait_for_workers());
          ControlFlow::Break(())
        }
      };
      if flow.is_break() {
        break;
      }
    }
  }

  fn handle_worker_result(&mut self, worker_id: usize, result: RenderResult) {
    let assignments = {
      let mut frame_state = self.frame_state.lock().expect("failed to lock frame state");
      self.coordinator.complete_worker(worker_id, result, &mut frame_state)
    };
    self.dispatch_assignments(assignments);
  }

  fn handle_command(&mut self, command: RenderCommand) -> ControlFlow<()> {
    let Some(batch) = self.coordinator.begin_command(command) else {
      return ControlFlow::Continue(());
    };
    self.drain_and_finish(batch)
  }

  fn handle_pause(&mut self) -> ControlFlow<()> {
    let Some(batch) = self.coordinator.begin_pause() else {
      return ControlFlow::Continue(());
    };
    self.drain_and_finish(batch)
  }

  fn drain_and_finish(&mut self, mut batch: PendingBatch) -> ControlFlow<()> {
    for message in self.wait_for_workers() {
      match message {
        Message::Render { command } => self.coordinator.apply_queued_command(&mut batch, command),
        Message::Pause => batch.pause(),
        Message::Shutdown => return ControlFlow::Break(()),
        Message::WorkerAvailable { .. } => {
          unreachable!("wait_for_workers consumes all WorkerAvailable messages")
        }
      }
    }
    let assignments = {
      let mut frame_state = self.frame_state.lock().expect("failed to lock frame state");
      self.coordinator.finish_batch(batch, &mut frame_state)
    };
    self.dispatch_assignments(assignments);
    ControlFlow::Continue(())
  }

  /// Blocks until all workers are available, collecting any non-worker messages received in the
  /// meantime.
  fn wait_for_workers(&mut self) -> Vec<Message> {
    let mut messages = Vec::new();
    while !self.coordinator.is_all_workers_available() {
      let message = self.receiver.recv().expect("failed to receive message");
      match message {
        Message::WorkerAvailable { worker_id, result: _ } => {
          self.coordinator.reclaim_worker(worker_id);
        }
        Message::Render { .. } | Message::Pause | Message::Shutdown => messages.push(message),
      }
    }
    messages.extend(self.receiver.try_iter());
    messages
  }

  fn dispatch_assignments(&self, assignments: Vec<WorkerAssignment>) {
    for assignment in assignments {
      self.workers[assignment.worker_id].work_on(assignment.task).expect("failed to work on task");
    }
  }
}

#[derive(Debug)]
struct WorkerCompletionHandler {
  sender: mpsc::Sender<Message>,
}

impl CompletionHandler<RenderTask> for WorkerCompletionHandler {
  fn on_complete(&self, worker_id: usize, result: RenderResult) {
    self
      .sender
      .send(Message::WorkerAvailable { worker_id, result })
      .expect("failed to send worker available message");
  }
}

#[cfg(test)]
mod tests {
  use std::num::NonZeroU32;

  use fractal_core::{Point, Size};

  use super::*;

  #[test]
  fn test_renderer_drains_queued_channel_bursts_and_shuts_down_cleanly() {
    let two = NonZeroU32::new(2).expect("non-zero");
    let (sender, receiver) = mpsc::channel();
    let frame_state = Arc::new(Mutex::new(FrameState::new()));
    let mut renderer =
      Renderer::new(RenderConfig::new(two), Arc::clone(&frame_state), &sender, receiver);
    let size = Size::new(8, 8);
    let mut last_idle = None;

    let mut updated_config = RenderConfig::new(two);
    updated_config.max_iterations = 64;
    sender
      .send(Message::Render { command: RenderCommand::SetConfig { config: updated_config } })
      .expect("send config");
    sender
      .send(Message::Render { command: RenderCommand::Pan { offset: Point::new(2.0, 0.0) } })
      .expect("send pan");

    assert!(renderer.handle_command(RenderCommand::SetSize { size }).is_continue());
    assert_eq!(
      frame_state
        .lock()
        .expect("lock frame state")
        .snapshot(size, &mut last_idle)
        .expect("snapshot")
        .render_id,
      1
    );

    // Queue a Shutdown while workers are active so `drain_and_finish` exits cleanly.
    sender.send(Message::Shutdown).expect("send shutdown");
    assert!(renderer.handle_pause().is_break());
  }
}
