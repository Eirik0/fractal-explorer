use super::*;

#[test]
fn task_control_current_pixel_and_interrupt_transitions() {
  let control = TaskControl::new(100, true);
  assert_eq!(control.current_pixel(), None);
  assert!(!control.is_interrupted());
  assert_eq!(control.check_interrupt(), Ok(()));
  assert!(control.can_split_above(50));

  control.set_current_pixel(Point::new(0, 0));
  assert_eq!(control.current_pixel(), Some(Point::new(0, 0)));

  control.set_current_pixel(Point::new(3_840, 2_160));
  assert_eq!(control.current_pixel(), Some(Point::new(3_840, 2_160)));

  control.request_yield();
  assert!(control.is_interrupted());
  assert!(!control.is_splitting());
  assert!(!control.can_split_above(50));
  assert_eq!(control.check_interrupt(), Err(Interrupt::Yield));

  control.request_split();
  assert!(control.is_interrupted());
  assert!(control.is_splitting());
  assert_eq!(control.check_interrupt(), Err(Interrupt::Split));

  // Cooperative yield must not clobber a higher-priority split or cancel.
  control.request_yield();
  assert_eq!(control.check_interrupt(), Err(Interrupt::Split));

  control.request_cancel();
  assert!(control.is_interrupted());
  assert_eq!(control.check_interrupt(), Err(Interrupt::Cancel));

  control.request_yield();
  assert_eq!(control.check_interrupt(), Err(Interrupt::Cancel));
}
