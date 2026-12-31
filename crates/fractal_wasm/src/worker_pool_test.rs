#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use fractal_core::{CartesianSpace, Point, Rect, SafeImage, Size, TaskControl};
use fractal_engine::render::{PassMask, RenderConfig, RenderStrategy, RenderWork};

use super::*;

#[test]
fn worker_pool_executes_tasks_wakes_doorbell_and_shuts_down_cleanly() {
  let max_threads = NonZeroU32::new(2).unwrap();
  let pool = WorkerPool::new(max_threads);
  assert_eq!(pool.len(), 2);
  let doorbell = FutexWord::new(0);
  let wake_count = Arc::new(AtomicUsize::new(0));
  let wake_counter = Arc::clone(&wake_count);
  let wake_latch = FrameWakeLatch::new(move || {
    wake_counter.fetch_add(1, Ordering::Relaxed);
  });

  // Out-of-bounds FFI worker IDs no-op gracefully without panicking.
  pool.run_worker_loop(99, &doorbell, &wake_latch);

  let size = Size::new(4, 4);
  let image = Arc::new(SafeImage::new(size));
  let mut config = RenderConfig::new(max_threads);
  config.max_iterations = 16;
  config.strategy = RenderStrategy::Scanline;
  config.passes = PassMask::try_new(1 << 5).unwrap();
  let space = CartesianSpace::new(size, Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
  let control = Arc::new(TaskControl::new(16, 5, false));
  let work = RenderWork::new(image.as_view(), config.strategy, config.passes);
  let task = RenderTask { config, work, cartesian_space: space, control };

  thread::scope(|scope| {
    let w0 = scope.spawn(|| pool.run_worker_loop(0, &doorbell, &wake_latch));
    let w1 = scope.spawn(|| pool.run_worker_loop(1, &doorbell, &wake_latch));

    wake_latch.arm();
    pool.dispatch(WorkerAssignment { worker_id: 0, task });

    loop {
      let observed = doorbell.load();
      if let Some(result) = pool.take_completed(0) {
        assert!(matches!(result, RenderResult::Complete));
        break;
      }
      doorbell.wait(observed, None);
    }

    pool.request_shutdown_all();
    w0.join().unwrap();
    w1.join().unwrap();
  });

  assert_eq!(wake_count.load(Ordering::Relaxed), 1);
  assert!(image.pixels().all(|px| px != 0));
}
