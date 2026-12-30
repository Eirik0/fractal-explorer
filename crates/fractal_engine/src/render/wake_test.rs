use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;

use super::*;

#[test]
fn frame_wake_latch_fires_once_per_armed_edge_and_ignores_disarmed_triggers() {
  let wake_count = Arc::new(AtomicUsize::new(0));
  let counter = Arc::clone(&wake_count);
  let latch = FrameWakeLatch::new(move || {
    counter.fetch_add(1, Ordering::Relaxed);
  });

  // Unarmed triggers are silent no-ops.
  for _ in 0..8 {
    latch.trigger();
  }
  assert_eq!(wake_count.load(Ordering::Relaxed), 0);

  // Disarming before triggering suppresses firing.
  latch.arm();
  assert!(format!("{latch:?}").contains("armed: true"));
  latch.disarm();
  assert!(format!("{latch:?}").contains("armed: false"));
  latch.trigger();
  assert_eq!(wake_count.load(Ordering::Relaxed), 0);

  // Multiple triggers against one armed edge fire strictly once.
  latch.arm();
  for _ in 0..16 {
    latch.trigger();
  }
  assert_eq!(wake_count.load(Ordering::Relaxed), 1);

  // Re-arming enables the next edge.
  latch.arm();
  latch.trigger();
  assert_eq!(wake_count.load(Ordering::Relaxed), 2);
}

#[test]
fn frame_wake_latch_concurrent_contenders_fire_strictly_once_per_arm() {
  #[cfg(miri)]
  const ROUNDS: usize = 8;
  #[cfg(not(miri))]
  const ROUNDS: usize = 64;

  let wake_count = Arc::new(AtomicUsize::new(0));
  let counter = Arc::clone(&wake_count);
  let latch = Arc::new(FrameWakeLatch::new(move || {
    counter.fetch_add(1, Ordering::Relaxed);
  }));

  for expected in 1..=ROUNDS {
    latch.arm();
    thread::scope(|scope| {
      for _ in 0..4 {
        let shared = Arc::clone(&latch);
        scope.spawn(move || {
          shared.trigger();
        });
      }
    });
    assert_eq!(wake_count.load(Ordering::Relaxed), expected);
  }
}

#[test]
fn frame_wake_latch_dekker_ordering_prevents_lost_wakes() {
  #[cfg(miri)]
  const ITEMS: usize = 8;
  #[cfg(not(miri))]
  const ITEMS: usize = 64;

  let dirty_bits = Arc::new(AtomicU64::new(0));
  let wake_signal = Arc::new(AtomicUsize::new(0));
  let signal_clone = Arc::clone(&wake_signal);
  let latch = Arc::new(FrameWakeLatch::new(move || {
    signal_clone.fetch_add(1, Ordering::Release);
  }));

  thread::scope(|scope| {
    let producer_bits = Arc::clone(&dirty_bits);
    let producer_latch = Arc::clone(&latch);
    let producer = scope.spawn(move || {
      for round in 0..ITEMS {
        let bit = 1_u64 << (round % 64);
        while (producer_bits.load(Ordering::Acquire) & bit) != 0 {
          thread::yield_now();
        }
        producer_bits.fetch_or(bit, Ordering::Release);
        producer_latch.trigger();
      }
    });

    let mut observed_items = 0_usize;
    let mut last_signal = 0_usize;
    while observed_items < ITEMS {
      latch.arm();
      let drained = dirty_bits.swap(0, Ordering::Acquire);
      if drained != 0 {
        latch.disarm();
        observed_items += drained.count_ones() as usize;
        continue;
      }
      // Wait for the wake signal (or another producer publish) without missing an edge.
      while wake_signal.load(Ordering::Acquire) == last_signal {
        if dirty_bits.load(Ordering::Acquire) != 0 {
          break;
        }
        thread::yield_now();
      }
      last_signal = wake_signal.load(Ordering::Acquire);
    }
    producer.join().expect("producer completes");
  });
}
