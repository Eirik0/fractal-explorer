use std::sync::Arc;
use std::thread;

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
  assert!(SplitEligibility::Ready > SplitEligibility::CoarseLocked);
  assert_eq!(control.split_eligibility(50), Some(SplitEligibility::Ready));
  assert_eq!(control.split_eligibility(100), None);

  let coarse_locked = TaskControl::new(100, 0, false);
  assert_eq!(coarse_locked.split_eligibility(50), Some(SplitEligibility::CoarseLocked));
  assert_eq!(coarse_locked.split_eligibility(100), None);
  coarse_locked.enable_split();
  assert_eq!(coarse_locked.split_eligibility(50), Some(SplitEligibility::Ready));

  // Arming deferred SplitWhenFine reserves a split slot without interrupting coarse passes,
  // promotes directly to Interrupt::Split upon enable_split(), and still honors cooperative yield.
  let deferred = TaskControl::new(100, 0, false);
  deferred.arm_split_when_fine();
  assert!(deferred.has_pending_split());
  assert!(!deferred.is_interrupted());
  assert_eq!(deferred.check_interrupt(), Ok(()));
  assert_eq!(deferred.split_eligibility(1), None);
  deferred.enable_split();
  assert!(deferred.is_interrupted());
  assert!(deferred.has_pending_split());
  assert_eq!(deferred.check_interrupt(), Err(Interrupt::Split));

  let yielding_deferred = TaskControl::new(100, 0, false);
  yielding_deferred.arm_split_when_fine();
  yielding_deferred.request_yield();
  assert!(yielding_deferred.is_interrupted());
  assert!(!yielding_deferred.has_pending_split());
  assert_eq!(yielding_deferred.check_interrupt(), Err(Interrupt::Yield));

  // Arming SplitWhenFine after enable_split() promotes immediately to Interrupt::Split.
  let already_fine = TaskControl::new(100, 5, true);
  already_fine.arm_split_when_fine();
  assert_eq!(already_fine.check_interrupt(), Err(Interrupt::Split));

  control.set_current_pixel(Point::new(0, 0));
  assert_eq!(control.current_pixel(), Some(Point::new(0, 0)));

  control.set_current_pixel(Point::new(3_840, 2_160));
  assert_eq!(control.current_pixel(), Some(Point::new(3_840, 2_160)));

  control.request_yield();
  assert!(control.is_interrupted());
  assert!(!control.has_pending_split());
  assert_eq!(control.split_eligibility(50), None);
  assert_eq!(control.check_interrupt(), Err(Interrupt::Yield));

  control.request_split();
  assert!(control.is_interrupted());
  assert!(control.has_pending_split());
  assert_eq!(control.check_interrupt(), Err(Interrupt::Split));

  // Cooperative yield must not clobber a higher-priority split or cancel.
  control.request_yield();
  assert_eq!(control.check_interrupt(), Err(Interrupt::Split));

  control.request_cancel();
  assert!(control.is_interrupted());
  assert!(!control.has_pending_split());
  assert_eq!(control.check_interrupt(), Err(Interrupt::Cancel));

  control.request_split();
  control.arm_split_when_fine();
  control.enable_split();
  control.request_yield();
  assert_eq!(control.check_interrupt(), Err(Interrupt::Cancel));
}

#[test]
fn concurrent_arm_split_when_fine_and_enable_split_converge_without_lost_splits_or_cancel_clobber()
{
  #[cfg(miri)]
  const ROUNDS: usize = 8;
  #[cfg(not(miri))]
  const ROUNDS: usize = 64;

  for _ in 0..ROUNDS {
    let control = Arc::new(TaskControl::new(1_000, 0, false));
    thread::scope(|scope| {
      let arm_control = Arc::clone(&control);
      scope.spawn(move || arm_control.arm_split_when_fine());
      control.enable_split();
    });
    assert_eq!(control.check_interrupt(), Err(Interrupt::Split));
    assert!(control.has_pending_split());

    let cancel_control = Arc::new(TaskControl::new(1_000, 0, false));
    cancel_control.arm_split_when_fine();
    thread::scope(|scope| {
      let enable_control = Arc::clone(&cancel_control);
      scope.spawn(move || enable_control.enable_split());
      cancel_control.request_cancel();
    });
    assert_eq!(cancel_control.check_interrupt(), Err(Interrupt::Cancel));
    assert!(!cancel_control.has_pending_split());
  }
}

#[cfg(not(miri))]
#[derive(Clone, Copy, Debug)]
enum ControlOp {
  ArmSplitWhenFine,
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
    Just(ControlOp::ArmSplitWhenFine),
    Just(ControlOp::EnableSplit),
    Just(ControlOp::RequestYield),
    Just(ControlOp::RequestSplit),
    Just(ControlOp::RequestCancel),
    (0_u32..=16_384, 0_u32..=16_384).prop_map(|(x, y)| ControlOp::SetPixel { x, y }),
    (0_u64..=1_000_000).prop_map(ControlOp::SetRemaining),
  ]
}

#[cfg(not(miri))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ModelState {
  CoarseLocked,
  FineReady,
  SplitWhenFine,
  Split,
  Cancel,
  Yield,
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
    let mut model = if can_split { ModelState::FineReady } else { ModelState::CoarseLocked };
    let mut model_pixel: Option<Point<u32>> = None;
    let mut model_remaining = initial_remaining;

    for op in ops {
      match op {
        ControlOp::ArmSplitWhenFine => {
          control.arm_split_when_fine();
          model = match model {
            ModelState::CoarseLocked => ModelState::SplitWhenFine,
            ModelState::FineReady => ModelState::Split,
            ModelState::SplitWhenFine
            | ModelState::Split
            | ModelState::Cancel
            | ModelState::Yield => model,
          };
        }
        ControlOp::EnableSplit => {
          control.enable_split();
          model = match model {
            ModelState::CoarseLocked => ModelState::FineReady,
            ModelState::SplitWhenFine => ModelState::Split,
            ModelState::FineReady
            | ModelState::Split
            | ModelState::Cancel
            | ModelState::Yield => model,
          };
        }
        ControlOp::RequestYield => {
          control.request_yield();
          if matches!(
            model,
            ModelState::CoarseLocked | ModelState::FineReady | ModelState::SplitWhenFine
          ) {
            model = ModelState::Yield;
          }
        }
        ControlOp::RequestSplit => {
          control.request_split();
          if model != ModelState::Cancel {
            model = ModelState::Split;
          }
        }
        ControlOp::RequestCancel => {
          control.request_cancel();
          model = ModelState::Cancel;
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

      let expected = match model {
        ModelState::CoarseLocked | ModelState::FineReady | ModelState::SplitWhenFine => Ok(()),
        ModelState::Split => Err(Interrupt::Split),
        ModelState::Cancel => Err(Interrupt::Cancel),
        ModelState::Yield => Err(Interrupt::Yield),
      };
      prop_assert_eq!(control.check_interrupt(), expected);
      prop_assert_eq!(control.is_interrupted(), expected.is_err());
      prop_assert_eq!(
        control.has_pending_split(),
        matches!(model, ModelState::SplitWhenFine | ModelState::Split)
      );
      prop_assert_eq!(control.current_pixel(), model_pixel);
      prop_assert_eq!(control.samples_remaining(), model_remaining);
      let expected_eligibility = if model_remaining > 10 {
        match model {
          ModelState::FineReady => Some(SplitEligibility::Ready),
          ModelState::CoarseLocked => Some(SplitEligibility::CoarseLocked),
          ModelState::SplitWhenFine | ModelState::Split | ModelState::Cancel | ModelState::Yield => {
            None
          }
        }
      } else {
        None
      };
      prop_assert_eq!(control.split_eligibility(10), expected_eligibility);
    }
  }
}
