use std::sync::mpsc;
use std::{io, thread};

pub trait Task: Send + 'static {
  type Output: Send;
  fn run(self) -> Self::Output;
}

pub trait CompletionHandler<T: Task>: Send + 'static {
  fn on_complete(&self, worker: &ThreadWorker<T>, result: T::Output);
}

/// A worker thread designed for orchestrated, synchronous task execution.
///
/// This worker uses a bounded channel (capacity 1) to prevent task accumulation.
///
/// The worker is intended to be used by an orchestrator that manages task interruption and waits for the worker to be
/// available before submitting new work.
#[derive(Debug)]
pub struct ThreadWorker<T> {
  id: usize,
  task_sender: mpsc::SyncSender<T>,
}

impl<T> Clone for ThreadWorker<T> {
  fn clone(&self) -> Self {
    Self { id: self.id, task_sender: self.task_sender.clone() }
  }
}

impl<T> ThreadWorker<T>
where
  T: Task,
{
  pub fn spawn<C>(id: usize, completion_handler: C) -> io::Result<Self>
  where
    C: CompletionHandler<T>,
  {
    let (task_sender, task_receiver) = mpsc::sync_channel(1);

    let worker = Self { id, task_sender };
    let worker_clone = worker.clone();

    let _ = thread::Builder::new().name(format!("ThreadWorker {id}")).spawn(move || {
      while let Ok(task) = task_receiver.recv() {
        let result = task.run();
        completion_handler.on_complete(&worker_clone, result);
      }
    })?;

    Ok(worker)
  }

  pub const fn id(&self) -> usize {
    self.id
  }

  pub fn work_on(&self, task: T) -> Result<(), mpsc::TrySendError<T>> {
    self.task_sender.try_send(task)
  }
}
