use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, mpsc};

use fractal_engine::render::{
  BeginCommand,
  FrameState,
  PendingBatch,
  RenderCommand,
  RenderConfig,
  RenderCoordinator,
  RenderResult,
  RenderTask,
  WorkerAssignment,
};
use tokio::sync::Notify;

use crate::thread_worker::{CompletionHandler, Task, ThreadWorker};

impl Task for RenderTask {
  type Output = RenderResult;

  fn run(self) -> Self::Output {
    Self::run(self)
  }
}

#[derive(Debug)]
pub(super) struct SharedFrameState {
  pub(super) applied_client_id: u64,
  pub(super) frame_state: FrameState,
}

impl SharedFrameState {
  pub(super) const fn new() -> Self {
    Self { applied_client_id: 0, frame_state: FrameState::new() }
  }
}

#[derive(Debug)]
pub(super) enum Message {
  BeginSession { client_id: u64 },
  Render { seq: u32, command: RenderCommand },
  WorkerAvailable { worker_id: usize, result: RenderResult },
  Pause,
  Shutdown,
}

#[derive(Debug)]
pub(super) struct Renderer {
  coordinator: RenderCoordinator,
  frame_state: Arc<Mutex<SharedFrameState>>,
  frame_notify: Arc<Notify>,
  // RFC-1857 drop order: join `workers` before dropping `receiver`.
  workers: Box<[ThreadWorker<RenderTask>]>,
  receiver: mpsc::Receiver<Message>,
}

impl Renderer {
  pub(super) fn new(
    config: RenderConfig,
    frame_state: Arc<Mutex<SharedFrameState>>,
    frame_notify: Arc<Notify>,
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

    Self {
      coordinator: RenderCoordinator::new(config),
      frame_state,
      frame_notify,
      workers,
      receiver,
    }
  }

  pub(super) fn run(&mut self) {
    while let Ok(message) = self.receiver.recv() {
      let flow = match message {
        Message::BeginSession { client_id } => {
          self.apply_begin_session(client_id);
          ControlFlow::Continue(())
        }
        Message::Render { seq, command } => self.handle_command(seq, command),
        Message::WorkerAvailable { worker_id, result } => {
          self.handle_worker_result(worker_id, result);
          ControlFlow::Continue(())
        }
        Message::Pause => self.handle_pause(),
        Message::Shutdown => {
          self.coordinator.cancel_active_workers();
          self.wait_for_workers();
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
      let mut shared = self.frame_state.lock().expect("failed to lock frame state");
      self.coordinator.complete_worker(worker_id, result, &mut shared.frame_state)
    };
    self.frame_notify.notify_waiters();
    self.dispatch_assignments(assignments);
  }

  fn handle_command(&mut self, seq: u32, command: RenderCommand) -> ControlFlow<()> {
    match self.coordinator.begin_command(seq, command) {
      BeginCommand::AcknowledgeNoOp { seq } => {
        {
          let mut shared = self.frame_state.lock().expect("failed to lock frame state");
          shared.frame_state.acknowledge_seq(seq);
        }
        self.frame_notify.notify_waiters();
        ControlFlow::Continue(())
      }
      BeginCommand::Drain { batch } => self.drain_and_finish(batch),
    }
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
        Message::BeginSession { client_id } => {
          batch.reset_acknowledged_seq();
          self.apply_begin_session(client_id);
        }
        Message::Render { seq, command } => {
          self.coordinator.apply_queued_command(&mut batch, seq, command);
        }
        Message::Pause => batch.pause(),
        Message::Shutdown => return ControlFlow::Break(()),
        Message::WorkerAvailable { .. } => {
          unreachable!("wait_for_workers consumes all WorkerAvailable messages")
        }
      }
    }
    let assignments = {
      let mut shared = self.frame_state.lock().expect("failed to lock frame state");
      self.coordinator.finish_batch(batch, &mut shared.frame_state)
    };
    self.frame_notify.notify_waiters();
    self.dispatch_assignments(assignments);
    ControlFlow::Continue(())
  }

  fn apply_begin_session(&self, client_id: u64) {
    let mut shared = self.frame_state.lock().expect("failed to lock frame state");
    shared.applied_client_id = client_id;
    shared.frame_state.begin_session();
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
        Message::BeginSession { .. }
        | Message::Render { .. }
        | Message::Pause
        | Message::Shutdown => messages.push(message),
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
