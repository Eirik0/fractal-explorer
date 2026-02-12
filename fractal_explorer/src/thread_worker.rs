use std::sync::mpsc;
use std::{io, thread};

pub enum Task {
  Run(Box<dyn FnOnce() + Send + 'static>),
}

/// A worker thread designed for orchestrated, synchronous task execution.
///
/// This worker uses a bounded channel (capacity 1) to prevent task accumulation.
///
/// The worker is intended to be used by an orchestrator that manages task interruption and waits for the worker to be
/// available before submitting new work.
#[derive(Clone)]
pub struct ThreadWorker {
  task_sender: mpsc::SyncSender<Task>,
}

impl ThreadWorker {
  pub fn spawn<F>(name: String, on_complete: F) -> io::Result<Self>
  where
    F: Fn(&Self) + Send + 'static,
  {
    let (task_sender, task_receiver) = mpsc::sync_channel(1);

    let worker = Self { task_sender };
    let worker_clone = worker.clone();

    thread::Builder::new().name(name).spawn(move || {
      while let Ok(task) = task_receiver.recv() {
        match task {
          Task::Run(runnable) => {
            runnable();
            on_complete(&worker_clone);
          }
        }
      }
    })?;

    Ok(worker)
  }

  pub fn work_on<F>(&self, task: F) -> Result<(), mpsc::TrySendError<Task>>
  where
    F: FnOnce() + Send + 'static,
  {
    self.task_sender.try_send(Task::Run(Box::new(task)))
  }
}
