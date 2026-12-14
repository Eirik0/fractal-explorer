use super::*;

#[test]
fn cycle_detector_finds_periodic_sequence_and_ignores_diverging() {
  let mut diverging = CycleDetector::new(0.0, 0.0);
  for i in 1..=32 {
    assert!(!diverging.check(f64::from(i), 0.0));
  }

  let mut periodic = CycleDetector::new(1.0, 0.0);
  let cycle = [(2.0, 0.0), (3.0, 0.0), (1.0, 0.0)];
  let detected = (0..12).any(|step| {
    let (x, y) = cycle[step % cycle.len()];
    periodic.check(x, y)
  });
  assert!(detected);
}
