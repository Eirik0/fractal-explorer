#[cfg(not(miri))]
use proptest::prelude::*;

use super::*;

#[test]
fn task_control_current_pixel_and_interrupt_transitions() {
  let control = TaskControl::new(100, 3, true);
  assert_eq!(control.current_pass(), 3);
  control.set_current_pass(5);
  assert_eq!(control.current_pass(), 5);
  assert_eq!(control.current_pixel(), None);
  assert!(!control.is_interrupted());
  assert_eq!(control.check_interrupt(), Ok(()));
  assert!(control.can_split_above(50));

  let coarse_locked = TaskControl::new(100, 0, false);
  assert!(!coarse_locked.can_split_above(50));
  coarse_locked.enable_split();
  assert!(coarse_locked.can_split_above(50));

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

#[cfg(not(miri))]
#[derive(Clone, Copy, Debug)]
enum ControlOp {
  EnableSplit,
  RequestCancel,
  RequestSplit,
  RequestYield,
  SetPixel { x: u32, y: u32 },
  SetRemaining(u64),
}

#[cfg(not(miri))]
fn control_op_strategy() -> impl Strategy<Value = ControlOp> {
  prop_oneof![
    Just(ControlOp::EnableSplit),
    Just(ControlOp::RequestYield),
    Just(ControlOp::RequestSplit),
    Just(ControlOp::RequestCancel),
    (0_u32..=16_384, 0_u32..=16_384).prop_map(|(x, y)| ControlOp::SetPixel { x, y }),
    (0_u64..=1_000_000).prop_map(ControlOp::SetRemaining),
  ]
}

#[cfg(not(miri))]
proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_task_control_stateful_trace_never_downgrades_split_or_cancel(
    initial_remaining in 0_u64..=10_000,
    can_split in any::<bool>(),
    ops in proptest::collection::vec(control_op_strategy(), 1..=24),
  ) {
    let control = TaskControl::new(initial_remaining, 0, can_split);
    let mut model_can_split = can_split;
    let mut model_interrupt: Option<Interrupt> = None;
    let mut model_pixel: Option<Point<u32>> = None;
    let mut model_remaining = initial_remaining;

    for op in ops {
      match op {
        ControlOp::EnableSplit => {
          control.enable_split();
          model_can_split = true;
        }
        ControlOp::RequestYield => {
          control.request_yield();
          if model_interrupt.is_none() {
            model_interrupt = Some(Interrupt::Yield);
          }
        }
        ControlOp::RequestSplit => {
          control.request_split();
          model_interrupt = Some(Interrupt::Split);
        }
        ControlOp::RequestCancel => {
          control.request_cancel();
          model_interrupt = Some(Interrupt::Cancel);
        }
        ControlOp::SetPixel { x, y } => {
          let pixel = Point::new(x, y);
          control.set_current_pixel(pixel);
          model_pixel = Some(pixel);
        }
        ControlOp::SetRemaining(rem) => {
          control.set_samples_remaining(rem);
          model_remaining = rem;
        }
      }

      let expected = model_interrupt.map_or(Ok(()), Err);
      prop_assert_eq!(control.check_interrupt(), expected);
      prop_assert_eq!(control.is_interrupted(), model_interrupt.is_some());
      prop_assert_eq!(control.is_splitting(), model_interrupt == Some(Interrupt::Split));
      prop_assert_eq!(control.current_pixel(), model_pixel);
      prop_assert_eq!(control.samples_remaining(), model_remaining);
      prop_assert_eq!(
        control.can_split_above(10),
        model_can_split && model_interrupt.is_none() && model_remaining > 10
      );
    }
  }
}
