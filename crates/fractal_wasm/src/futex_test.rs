#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
#[cfg(not(miri))]
use std::time::Instant;

use super::*;

#[test]
fn futex_returns_immediately_when_expected_value_diverges() {
  let futex = FutexWord::new(7);
  assert!(!futex.as_i32_ptr().is_null());
  assert_eq!(futex.load(), 7);
  futex.wait(0, None);
  assert!(!futex.transition_if_equal(0, 99));
  assert_eq!(futex.load(), 7);
  assert!(futex.transition_if_equal(7, 8));
  assert_eq!(futex.load(), 8);
  assert_eq!(futex.bump_and_wake_one(), 9);
  assert_eq!(futex.load(), 9);
  assert_eq!(encode_wait_timeout_ns(None), -1);
  assert_eq!(encode_wait_timeout_ns(Some(Duration::from_millis(5))), 5_000_000);
  assert_eq!(encode_wait_timeout_ns(Some(Duration::MAX)), -1);
}

#[test]
fn futex_parks_and_wakes_waiter_across_threads() {
  let futex = FutexWord::new(0);
  let ready = AtomicBool::new(false);

  thread::scope(|scope| {
    let waiter = scope.spawn(|| {
      ready.store(true, Ordering::Release);
      while futex.load() == 0 {
        futex.wait(0, None);
      }
      futex.load()
    });

    while !ready.load(Ordering::Acquire) {
      thread::yield_now();
    }
    futex.store_and_wake_one(42);
    assert_eq!(waiter.join().unwrap(), 42);
  });

  futex.store_and_wake_all(99);
  assert_eq!(futex.load(), 99);
}

#[cfg(not(miri))]
#[test]
fn futex_timed_wait_expires_cleanly_without_wake() {
  let futex = FutexWord::new(5);
  let mismatch_start = Instant::now();
  futex.wait(99, Some(Duration::from_secs(5)));
  assert!(mismatch_start.elapsed() < Duration::from_millis(500));

  let wait_start = Instant::now();
  futex.wait(5, Some(Duration::from_millis(25)));
  assert!(wait_start.elapsed() >= Duration::from_millis(10));
  assert_eq!(futex.load(), 5);
}
