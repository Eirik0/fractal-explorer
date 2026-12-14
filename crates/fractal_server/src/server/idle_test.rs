use super::*;

#[test]
fn idle_tracker_enforces_initial_startup_grace_and_touch_activity() {
  let mut mono = Instant::now();
  let mut wall = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
  let mut tracker = IdleTracker::new(mono, wall);

  for _ in 0..59 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }

  // Activity touch before first WebSocket resets the full 60s startup grace window.
  assert!(tracker.try_touch_activity(mono, wall));
  for _ in 0..59 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }

  mono += IDLE_POLL_INTERVAL;
  wall += IDLE_POLL_INTERVAL;
  assert!(tracker.poll_tick(mono, wall));
  assert!(!tracker.try_touch_activity(mono, wall));
}

#[test]
fn idle_tracker_enforces_disconnect_grace_window_and_cancels_on_reconnect() {
  let mut mono = Instant::now();
  let mut wall = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
  let mut tracker = IdleTracker::new(mono, wall);

  tracker.on_connect(mono, wall);
  for _ in 0..30 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }

  tracker.on_disconnect(mono, wall);
  for _ in 0..19 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }

  // Reconnecting at 19s resets the countdown.
  tracker.on_connect(mono, wall);
  mono += IDLE_POLL_INTERVAL;
  wall += IDLE_POLL_INTERVAL;
  assert!(!tracker.poll_tick(mono, wall));

  // Overlapping second tab disconnect must not start idle timer while first remains connected.
  tracker.on_connect(mono, wall);
  tracker.on_disconnect(mono, wall);
  for _ in 0..25 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }

  // Final disconnect starts a full 20s grace window.
  tracker.on_disconnect(mono, wall);
  for _ in 0..19 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }
  mono += IDLE_POLL_INTERVAL;
  wall += IDLE_POLL_INTERVAL;
  assert!(tracker.poll_tick(mono, wall));
  assert!(!tracker.try_touch_activity(mono, wall));
}

#[test]
fn idle_tracker_resets_after_wall_clock_or_monotonic_sleep_jump() {
  let mut mono = Instant::now();
  let mut wall = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
  let mut tracker = IdleTracker::new(mono, wall);
  tracker.on_connect(mono, wall);
  tracker.on_disconnect(mono, wall);

  for _ in 0..15 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }

  // Simulate OS suspend where wall clock jumps forward by 2 hours while monotonic advances only
  // 1s.
  mono += IDLE_POLL_INTERVAL;
  wall += Duration::from_secs(7_200);
  assert!(!tracker.poll_tick(mono, wall));

  for _ in 0..15 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }

  // Simulate OS suspend where monotonic clock jumps forward by 10s while wall advances only 1s.
  mono += Duration::from_secs(10);
  wall += IDLE_POLL_INTERVAL;
  assert!(!tracker.poll_tick(mono, wall));

  // Must observe a fresh full 20s of awake ticks before exiting.
  for _ in 0..19 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }
  mono += IDLE_POLL_INTERVAL;
  wall += IDLE_POLL_INTERVAL;
  assert!(tracker.poll_tick(mono, wall));
}

#[test]
fn idle_tracker_handles_ntp_backward_wall_clock_and_activity_touch() {
  let mut mono = Instant::now();
  let mut wall = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
  let mut tracker = IdleTracker::new(mono, wall);
  tracker.on_connect(mono, wall);
  tracker.on_disconnect(mono, wall);

  for _ in 0..15 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }

  // Activity touch (e.g., /api/health or /launch) resets the 20s window.
  assert!(tracker.try_touch_activity(mono, wall));
  for _ in 0..18 {
    mono += IDLE_POLL_INTERVAL;
    wall += IDLE_POLL_INTERVAL;
    assert!(!tracker.poll_tick(mono, wall));
  }

  // Backward NTP adjustment still advances safely by monotonic tick (19s -> 20s).
  mono += IDLE_POLL_INTERVAL;
  wall -= Duration::from_secs(30);
  assert!(!tracker.poll_tick(mono, wall));

  mono += IDLE_POLL_INTERVAL;
  wall += IDLE_POLL_INTERVAL;
  assert!(tracker.poll_tick(mono, wall));
}
