use fractal_core::{DIRTY_TILE_SIZE, Point, Rect, Size, ViewTransform};

use super::pass::{BASE_STAGE_PASS_COUNT, PASS_COUNT, PassMask};

/// Uniform-region stage returned by [`ValidRects::next_stage`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct NextStage {
  pub(super) stage: PassMask,
  pub(super) valid_rect: Option<Rect<u32>>,
}

/// Nested monotonic per-pass valid rectangles (`valid_rect[p + 1] <= valid_rect[p]`) tracking
/// exact preserved pixel coverage across lossless integer backing-pixel pans (`240 B`, zero heap
/// allocations).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ValidRects {
  rects: [Option<Rect<u32>>; PASS_COUNT],
}

impl ValidRects {
  pub(super) const fn empty() -> Self {
    Self { rects: [None; PASS_COUNT] }
  }

  pub(super) const fn clear(&mut self) {
    self.rects = [None; PASS_COUNT];
  }

  pub(super) const fn rect_for(&self, pass_index: usize) -> Option<Rect<u32>> {
    self.rects[pass_index]
  }

  /// Shifts and clips every pass's valid rectangle by `(dx, dy)` within `viewport`, returning the
  /// bounding preserved rectangle if at least one pass survived on screen.
  pub(super) fn shift(&mut self, dx: i32, dy: i32, viewport: Size<u32>) -> Option<Rect<u32>> {
    for slot in &mut self.rects {
      *slot = slot.and_then(|rect| shift_and_clip_rect(rect, dx, dy, viewport));
    }
    self.union_bounds()
  }

  /// Marks every pass in `stage` valid across the full `viewport`.
  pub(super) const fn record_stage_completed(&mut self, stage: PassMask, viewport: Size<u32>) {
    let full = full_viewport_rect(viewport);
    let mut mask = stage.bits();
    while mask != 0 {
      let pass_index = mask.trailing_zeros() as usize;
      mask &= mask - 1;
      self.rects[pass_index] = Some(full);
    }
  }

  /// Reconstructs per-pass valid rectangles from `baseline` and the bitmask of passes actually
  /// published to the client mirror during the cancelled render: any published pass is guaranteed
  /// full-viewport complete across `viewport`, while unpublished passes revert to `baseline`.
  pub(super) const fn restore_to_published(
    &mut self,
    baseline: &Self,
    published_mask: u16,
    viewport: Size<u32>,
  ) {
    let full = Some(full_viewport_rect(viewport));
    let mut pass_index = 0;
    while pass_index < PASS_COUNT {
      self.rects[pass_index] = if (published_mask & (1_u16 << pass_index)) != 0 {
        full
      } else {
        baseline.rects[pass_index]
      };
      pass_index += 1;
    }
  }

  /// Returns the next uniform-region stage by grouping consecutive enabled passes within the same
  /// tier (`1/4096..1x` vs `4x..4096x`) that share an identical incomplete `valid_rect`.
  pub(super) fn next_stage(&self, enabled: PassMask, viewport: Size<u32>) -> Option<NextStage> {
    let full = full_viewport_rect(viewport);
    let (first_pass, target_valid) = enabled
      .iter_from(0)
      .find(|&(pass_index, _)| self.rects[pass_index] != Some(full))
      .map(|(pass_index, _)| (pass_index, self.rects[pass_index]))?;
    let in_base_tier = first_pass < BASE_STAGE_PASS_COUNT;

    let mut stage_bits = 0_u16;
    for (pass_index, _) in enabled.iter_from(first_pass) {
      if (pass_index < BASE_STAGE_PASS_COUNT) != in_base_tier
        || self.rects[pass_index] != target_valid
      {
        break;
      }
      stage_bits |= 1_u16 << pass_index;
    }
    let stage = PassMask::try_new(stage_bits).expect("incomplete pass produces non-empty stage");
    Some(NextStage { stage, valid_rect: target_valid })
  }

  fn union_bounds(&self) -> Option<Rect<u32>> {
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for rect in self.rects.into_iter().flatten() {
      let x0 = rect.origin.x;
      let y0 = rect.origin.y;
      let x1 = x0 + rect.size.width;
      let y1 = y0 + rect.size.height;
      bounds = Some(match bounds {
        Some((bx0, by0, bx1, by1)) => (bx0.min(x0), by0.min(y0), bx1.max(x1), by1.max(y1)),
        None => (x0, y0, x1, y1),
      });
    }
    bounds.map(|(x0, y0, x1, y1)| Rect::new(Point::new(x0, y0), Size::new(x1 - x0, y1 - y0)))
  }
}

/// Partitions `viewport \ valid` into strictly disjoint rectangles separated into:
/// 1. `64`-aligned bulk regions outside `valid`'s enclosing `64x64` tile box (preserving
///    single-writer `64x64` tile ownership and full strided coarse transmission), and
/// 2. `<= 63 px` boundary fringes strictly inside `valid`'s `64x64` tile perimeter (whose tiles
///    already lock `tile_steps == 1` to prevent strided erosion of preserved pixels).
///
/// `proof-ref: concurrency_01#lossless-pan-shift-published-clamping-and-disjoint-strips`
pub(super) fn decompose_exposed_regions(
  viewport: Size<u32>,
  valid: Option<Rect<u32>>,
) -> Vec<Rect<u32>> {
  let full = full_viewport_rect(viewport);
  let Some(valid_rect) = valid else {
    return vec![full];
  };
  if valid_rect == full {
    return Vec::new();
  }

  let left_aligned = (valid_rect.origin.x / DIRTY_TILE_SIZE) * DIRTY_TILE_SIZE;
  let top_aligned = (valid_rect.origin.y / DIRTY_TILE_SIZE) * DIRTY_TILE_SIZE;
  let right_aligned = (valid_rect.origin.x + valid_rect.size.width)
    .next_multiple_of(DIRTY_TILE_SIZE)
    .min(viewport.width);
  let bottom_aligned = (valid_rect.origin.y + valid_rect.size.height)
    .next_multiple_of(DIRTY_TILE_SIZE)
    .min(viewport.height);
  let aligned_box = Rect::new(
    Point::new(left_aligned, top_aligned),
    Size::new(right_aligned - left_aligned, bottom_aligned - top_aligned),
  );

  let mut regions = Vec::with_capacity(8);
  regions.extend(cropped_regions(full, aligned_box).into_iter().flatten());
  regions.extend(cropped_regions(aligned_box, valid_rect).into_iter().flatten());
  regions
}

/// Decomposes `outer \ inner` into up to four disjoint non-empty rectangles (top, bottom, left,
/// right).
pub(super) const fn cropped_regions(outer: Rect<u32>, inner: Rect<u32>) -> [Option<Rect<u32>>; 4] {
  let outer_right = outer.origin.x + outer.size.width;
  let outer_bottom = outer.origin.y + outer.size.height;
  let inner_right = inner.origin.x + inner.size.width;
  let inner_bottom = inner.origin.y + inner.size.height;
  assert!(inner.size.width > 0, "cropped sub-rect width must be non-zero");
  assert!(inner.size.height > 0, "cropped sub-rect height must be non-zero");
  assert!(inner.origin.x >= outer.origin.x, "cropped sub-rect left edge must lie within outer");
  assert!(inner.origin.y >= outer.origin.y, "cropped sub-rect top edge must lie within outer");
  assert!(inner_right <= outer_right, "cropped sub-rect right edge must lie within outer");
  assert!(inner_bottom <= outer_bottom, "cropped sub-rect bottom edge must lie within outer");

  let top = if inner.origin.y > outer.origin.y {
    Some(Rect::new(outer.origin, Size::new(outer.size.width, inner.origin.y - outer.origin.y)))
  } else {
    None
  };
  let bottom = if outer_bottom > inner_bottom {
    Some(Rect::new(
      Point::new(outer.origin.x, inner_bottom),
      Size::new(outer.size.width, outer_bottom - inner_bottom),
    ))
  } else {
    None
  };
  let left = if inner.origin.x > outer.origin.x {
    Some(Rect::new(
      Point::new(outer.origin.x, inner.origin.y),
      Size::new(inner.origin.x - outer.origin.x, inner.size.height),
    ))
  } else {
    None
  };
  let right = if outer_right > inner_right {
    Some(Rect::new(
      Point::new(inner_right, inner.origin.y),
      Size::new(outer_right - inner_right, inner.size.height),
    ))
  } else {
    None
  };

  [top, bottom, left, right]
}

/// Returns `Some((dx, dy))` when `transform` is a pure finite integer backing-pixel translation
/// with zero zoom or rotation delta.
pub(super) fn exact_integer_pan(transform: ViewTransform) -> Option<(i32, i32)> {
  if transform.log_scale != 0.0 || transform.delta_rotation != 0.0 {
    return None;
  }
  let dx = transform.offset.x;
  let dy = transform.offset.y;
  // Subtracting `floor()` yields `NaN` for `NaN`/`+-inf`, rejecting non-finite and fractional
  // deltas in one check.
  if (dx - dx.floor()) != 0.0 || (dy - dy.floor()) != 0.0 {
    return None;
  }
  if dx < f64::from(i32::MIN)
    || dx > f64::from(i32::MAX)
    || dy < f64::from(i32::MIN)
    || dy > f64::from(i32::MAX)
  {
    return None;
  }
  #[expect(
    clippy::cast_possible_truncation,
    reason = "verified finite integer within i32::MIN..=i32::MAX"
  )]
  Some((dx as i32, dy as i32))
}

const fn full_viewport_rect(viewport: Size<u32>) -> Rect<u32> {
  Rect::new(Point::new(0, 0), viewport)
}

fn shift_and_clip_rect(
  rect: Rect<u32>,
  dx: i32,
  dy: i32,
  viewport: Size<u32>,
) -> Option<Rect<u32>> {
  let x0 = (i64::from(rect.origin.x) + i64::from(dx)).clamp(0, i64::from(viewport.width));
  let y0 = (i64::from(rect.origin.y) + i64::from(dy)).clamp(0, i64::from(viewport.height));
  let x1 = (i64::from(rect.origin.x) + i64::from(rect.size.width) + i64::from(dx))
    .clamp(0, i64::from(viewport.width));
  let y1 = (i64::from(rect.origin.y) + i64::from(rect.size.height) + i64::from(dy))
    .clamp(0, i64::from(viewport.height));
  if x0 >= x1 || y0 >= y1 {
    return None;
  }
  #[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped coordinates lie within 0..=viewport dimensions (u32)"
  )]
  Some(Rect::new(Point::new(x0 as u32, y0 as u32), Size::new((x1 - x0) as u32, (y1 - y0) as u32)))
}

#[cfg(test)]
#[path = "valid_rects_test.rs"]
mod tests;
