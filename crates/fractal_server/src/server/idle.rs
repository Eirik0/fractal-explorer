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
#[path = "idle_test.rs"]
mod tests;
