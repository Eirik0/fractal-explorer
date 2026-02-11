use std::sync::mpsc;
use std::thread;

enum Task {
  Run(Box<dyn FnOnce() + Send + 'static>),
}

pub struct ThreadWorker {
  task_sender: mpsc::SyncSender<Task>,
}

impl ThreadWorker {
  pub fn new<F>(name: String, on_complete: F) -> Self
  where
    F: Fn() + Send + 'static,
  {
    let (task_sender, task_receiver) = mpsc::sync_channel(1);

    thread::Builder::new()
      .name(name)
      .spawn(move || {
        while let Ok(task) = task_receiver.recv() {
          match task {
            Task::Run(runnable) => {
              runnable();
              on_complete();
            }
          }
        }
      })
      .expect("failed to spawn thread");

    Self { task_sender }
  }

  pub fn work_on<F>(&self, task: F)
  where
    F: FnOnce() + Send + 'static,
  {
    self.task_sender.send(Task::Run(Box::new(task))).expect("failed to send task to worker thread");
  }
}
