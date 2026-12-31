use super::super::pass::{PASSES, PassMask};

#[must_use]
pub(crate) const fn pass_mask(step: u32, samples: u32) -> PassMask {
  let mut index = 0;
  while index < PASSES.len() {
    if PASSES[index].step == step && PASSES[index].samples == samples {
      return PassMask::try_new(1_u16 << index).expect("configured pass bit is valid");
    }
    index += 1;
  }
  panic!("requested (step, samples) does not match any configured RenderPass");
}

#[must_use]
pub(crate) const fn union_masks(first: PassMask, second: PassMask) -> PassMask {
  PassMask::try_new(first.bits() | second.bits()).expect("union of valid pass masks is valid")
}
