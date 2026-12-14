use std::time::{Duration, Instant, SystemTime};

pub(crate) const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(1);

const INITIAL_STARTUP_GRACE_PERIOD: Duration = Duration::from_secs(60);
const DISCONNECT_GRACE_PERIOD: Duration = Duration::from_secs(20);
// Any single poll interval observing more than 5x the expected tick period indicates an OS
// sleep/suspend jump.
const SUSPEND_JUMP_THRESHOLD: Duration = Duration::from_secs(5);
const MAX_TICK_CREDIT: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub(crate) struct IdleTracker {
  active_connections: usize,
  shutting_down: bool,
  grace_target: Duration,
  elapsed_awake: Duration,
  last_monotonic: Instant,
  last_wall: SystemTime,
}

impl IdleTracker {
  #[must_use]
  pub(crate) const fn new(now_monotonic: Instant, now_wall: SystemTime) -> Self {
    Self {
      active_connections: 0,
      shutting_down: false,
      grace_target: INITIAL_STARTUP_GRACE_PERIOD,
      elapsed_awake: Duration::ZERO,
      last_monotonic: now_monotonic,
      last_wall: now_wall,
    }
  }

  pub(crate) const fn on_connect(&mut self, now_monotonic: Instant, now_wall: SystemTime) {
    self.active_connections += 1;
    self.elapsed_awake = Duration::ZERO;
    self.last_monotonic = now_monotonic;
    self.last_wall = now_wall;
  }

  pub(crate) fn on_disconnect(&mut self, now_monotonic: Instant, now_wall: SystemTime) {
    assert!(self.active_connections > 0, "disconnect without active connection");
    self.active_connections -= 1;
    self.last_monotonic = now_monotonic;
    self.last_wall = now_wall;
    if self.active_connections == 0 {
      self.grace_target = DISCONNECT_GRACE_PERIOD;
      self.elapsed_awake = Duration::ZERO;
    }
  }

  /// Resets idle elapsed time and returns `false` once idle shutdown has already been committed.
  pub(crate) const fn try_touch_activity(
    &mut self,
    now_monotonic: Instant,
    now_wall: SystemTime,
  ) -> bool {
    if self.shutting_down {
      return false;
    }
    self.elapsed_awake = Duration::ZERO;
    self.last_monotonic = now_monotonic;
    self.last_wall = now_wall;
    true
  }

  /// Advances the idle clock and returns `true` when the server should shut down.
  pub(crate) fn poll_tick(&mut self, now_monotonic: Instant, now_wall: SystemTime) -> bool {
    let mono_delta = now_monotonic.saturating_duration_since(self.last_monotonic);
    let wall_delta = now_wall.duration_since(self.last_wall).ok();
    self.last_monotonic = now_monotonic;
    self.last_wall = now_wall;

    if self.shutting_down {
      return true;
    }
    if self.active_connections > 0 {
      self.elapsed_awake = Duration::ZERO;
      return false;
    }

    let suspended = mono_delta > SUSPEND_JUMP_THRESHOLD
      || wall_delta.is_some_and(|delta| delta > SUSPEND_JUMP_THRESHOLD);
    if suspended {
      // After OS sleep/hibernate, grant a fresh grace window so waking browser tabs can reconnect.
      self.elapsed_awake = Duration::ZERO;
      return false;
    }

    let step = wall_delta.map_or(mono_delta, |wall| mono_delta.min(wall)).min(MAX_TICK_CREDIT);
    self.elapsed_awake = self.elapsed_awake.saturating_add(step);
    if self.elapsed_awake >= self.grace_target {
      self.shutting_down = true;
      return true;
    }
    false
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_idle_tracker_enforces_initial_startup_grace_and_touch_activity() {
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
  fn test_idle_tracker_enforces_disconnect_grace_window_and_cancels_on_reconnect() {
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
  fn test_idle_tracker_resets_after_wall_clock_or_monotonic_sleep_jump() {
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
  fn test_idle_tracker_handles_ntp_backward_wall_clock_and_activity_touch() {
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
}
