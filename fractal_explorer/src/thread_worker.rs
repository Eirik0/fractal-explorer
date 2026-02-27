use std::sync::mpsc;
use std::{io, thread};

pub trait Task: Send + 'static {
  fn run(self);
}

pub trait CompletionHandler<T: Task>: Send + 'static {
  fn on_complete(&self, worker: &ThreadWorker<T>);
}

/// A worker thread designed for orchestrated, synchronous task execution.
///
/// This worker uses a bounded channel (capacity 1) to prevent task accumulation.
///
/// The worker is intended to be used by an orchestrator that manages task interruption and waits for the worker to be
/// available before submitting new work.
#[derive(Debug)]
pub struct ThreadWorker<T> {
  name: String,
  task_sender: mpsc::SyncSender<T>,
}

impl<T> Clone for ThreadWorker<T> {
  fn clone(&self) -> Self {
    Self { name: self.name.clone(), task_sender: self.task_sender.clone() }
  }
}

impl<T> ThreadWorker<T>
where
  T: Task,
{
  pub fn spawn<C>(name: String, completion_handler: C) -> io::Result<Self>
  where
    C: CompletionHandler<T>,
  {
    let (task_sender, task_receiver) = mpsc::sync_channel(1);

    let worker = Self { name: name.clone(), task_sender };
    let worker_clone = worker.clone();

    thread::Builder::new().name(name).spawn(move || {
      while let Ok(task) = task_receiver.recv() {
        task.run();
        completion_handler.on_complete(&worker_clone);
      }
    })?;

    Ok(worker)
  }

  pub fn work_on(&self, task: T) -> Result<(), mpsc::TrySendError<T>> {
    self.task_sender.try_send(task)
  }
}
