use std::sync::mpsc;
use std::{io, thread};

pub(crate) trait Task: Send + 'static {
  type Output: Send;
  fn run(self) -> Self::Output;
}

pub(crate) trait CompletionHandler<T: Task>: Send + 'static {
  fn on_complete(&self, worker_id: usize, result: T::Output);
}

/// A worker thread with a capacity-1 task channel managed by a single orchestrator.
#[derive(Debug)]
#[must_use]
pub(crate) struct ThreadWorker<T> {
  task_sender: Option<mpsc::SyncSender<T>>,
  join_handle: Option<thread::JoinHandle<()>>,
}

impl<T> ThreadWorker<T>
where
  T: Task,
{
  pub(crate) fn spawn<C>(id: usize, completion_handler: C) -> io::Result<Self>
  where
    C: CompletionHandler<T>,
  {
    let (task_sender, task_receiver) = mpsc::sync_channel::<T>(1);

    let join_handle =
      thread::Builder::new().name(format!("ThreadWorker {id}")).spawn(move || {
        while let Ok(task) = task_receiver.recv() {
          let result = task.run();
          completion_handler.on_complete(id, result);
        }
      })?;

    Ok(Self { task_sender: Some(task_sender), join_handle: Some(join_handle) })
  }

  pub(crate) fn work_on(&self, task: T) -> Result<(), mpsc::TrySendError<T>> {
    self.task_sender.as_ref().expect("worker channel open before drop").try_send(task)
  }
}

impl<T> Drop for ThreadWorker<T> {
  fn drop(&mut self) {
    drop(self.task_sender.take());
    if let Some(join_handle) = self.join_handle.take() {
      drop(join_handle.join());
    }
  }
}

#[cfg(test)]
#[path = "thread_worker_test.rs"]
mod tests;
