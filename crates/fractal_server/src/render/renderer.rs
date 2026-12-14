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
#[path = "renderer_test.rs"]
mod tests;
