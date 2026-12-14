use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};

use super::*;

struct MultiplyTask {
  value: u32,
}

impl Task for MultiplyTask {
  type Output = u32;

  fn run(self) -> Self::Output {
    self.value * 2
  }
}

struct BlockingTask {
  started: Arc<Barrier>,
  release: Arc<Barrier>,
}

impl Task for BlockingTask {
  type Output = ();

  fn run(self) -> Self::Output {
    self.started.wait();
    self.release.wait();
  }
}

struct ChannelHandler<T> {
  sender: mpsc::Sender<(usize, T)>,
}

impl<T: Task> CompletionHandler<T> for ChannelHandler<T::Output> {
  fn on_complete(&self, worker_id: usize, result: T::Output) {
    drop(self.sender.send((worker_id, result)));
  }
}

struct DropTrackerHandler {
  dropped: Arc<AtomicBool>,
}

impl Drop for DropTrackerHandler {
  fn drop(&mut self) {
    self.dropped.store(true, Ordering::SeqCst);
  }
}

impl<T: Task> CompletionHandler<T> for DropTrackerHandler {
  fn on_complete(&self, _worker_id: usize, _result: T::Output) {}
}

#[test]
fn thread_worker_executes_tasks_and_reports_id() {
  let (sender, receiver) = mpsc::channel();
  let worker = ThreadWorker::spawn(7, ChannelHandler { sender }).unwrap();

  worker.work_on(MultiplyTask { value: 21 }).unwrap();
  assert_eq!(receiver.recv().unwrap(), (7, 42));
}

#[test]
fn thread_worker_joins_cleanly_on_drop() {
  let dropped = Arc::new(AtomicBool::new(false));
  let worker =
    ThreadWorker::<MultiplyTask>::spawn(3, DropTrackerHandler { dropped: Arc::clone(&dropped) })
      .unwrap();
  worker.work_on(MultiplyTask { value: 5 }).unwrap();
  drop(worker);
  assert!(dropped.load(Ordering::SeqCst));
}

#[test]
fn thread_worker_capacity_one_queue_limit() {
  let (sender, receiver) = mpsc::channel();
  let worker = ThreadWorker::spawn(0, ChannelHandler { sender }).unwrap();
  let started = Arc::new(Barrier::new(2));
  let release = Arc::new(Barrier::new(2));

  worker
    .work_on(BlockingTask { started: Arc::clone(&started), release: Arc::clone(&release) })
    .unwrap();
  started.wait();

  let queued_started = Arc::new(Barrier::new(2));
  let queued_release = Arc::new(Barrier::new(2));
  worker
    .work_on(BlockingTask {
      started: Arc::clone(&queued_started),
      release: Arc::clone(&queued_release),
    })
    .unwrap();

  let overflow = worker.work_on(BlockingTask {
    started: Arc::new(Barrier::new(1)),
    release: Arc::new(Barrier::new(1)),
  });
  assert!(matches!(overflow, Err(mpsc::TrySendError::Full(_))));

  release.wait();
  assert_eq!(receiver.recv().unwrap(), (0, ()));

  queued_started.wait();
  queued_release.wait();
  assert_eq!(receiver.recv().unwrap(), (0, ()));
}
