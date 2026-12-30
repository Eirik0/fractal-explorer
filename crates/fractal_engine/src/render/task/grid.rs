use fractal_core::{DIRTY_TILE_SIZE, Point, Rect, SafeImageView, Size};

use super::super::pass::{PASSES, PassMask};

pub(super) type SplitGridHalf<S> = (SafeImageView, Option<Box<S>>);

pub(super) trait GridState: Sized {
  fn grid_size(&self) -> Size<u32>;
  fn pending_cells(&self) -> u64;
  fn active_bounds(&self) -> Rect<u32>;
  fn slice(&self, sub_rect: Rect<u32>) -> Self;
}

pub(super) fn count_grid_remaining_samples<S: GridState>(
  size: Size<u32>,
  pass_index: usize,
  passes: PassMask,
  state: Option<&S>,
) -> u64 {
  let current_pass = PASSES[pass_index];
  let current_samples = state.map_or_else(
    || current_pass.samples_remaining(Point::new(0, 0), size),
    |current| current.pending_cells() * current_pass.samples_per_pixel(),
  );
  let later_samples: u64 = passes
    .iter_after(pass_index)
    .map(|(_, pass)| pass.samples_remaining(Point::new(0, 0), size))
    .sum();
  current_samples + later_samples
}

struct GridPartition {
  first_image: SafeImageView,
  second_image: SafeImageView,
  first_rect: Rect<u32>,
  second_rect: Rect<u32>,
}

pub(super) fn split_active_grid<S: GridState>(
  mut image: SafeImageView,
  pass_index: usize,
  passes: PassMask,
  mut state: S,
) -> (SplitGridHalf<S>, Option<SplitGridHalf<S>>) {
  let step = PASSES[pass_index].step;
  let align = if step > 1 { DIRTY_TILE_SIZE } else { 1 };
  if pass_index == passes.last_pass() && step == 1 {
    let crop_rect = state.active_bounds();
    if crop_rect.size != image.bounds().size {
      state = state.slice(crop_rect);
      image = image.crop(crop_rect);
    }
  }

  if !image.can_split_aligned(align) {
    return ((image, Some(Box::new(state))), None);
  }

  let parent_size = state.grid_size();
  let partition = if image.is_landscape() {
    split_vertically(image, parent_size, step, align)
  } else {
    split_horizontally(image, parent_size, step, align)
  };

  let first_state = Some(Box::new(state.slice(partition.first_rect)));
  let second_state = Some(Box::new(state.slice(partition.second_rect)));
  ((partition.first_image, first_state), Some((partition.second_image, second_state)))
}

fn split_vertically(
  image: SafeImageView,
  parent_size: Size<u32>,
  step: u32,
  align: u32,
) -> GridPartition {
  let (first_image, second_image) = image.split_vertically_aligned(align);
  let left_pixel_width = first_image.bounds().size.width;
  debug_assert!(
    left_pixel_width.is_multiple_of(step),
    "aligned vertical split width must divide cleanly by pass step"
  );
  let right_origin_x = left_pixel_width / step;
  let first_rect = Rect::new(Point::new(0, 0), Size::new(right_origin_x, parent_size.height));
  let second_rect = Rect::new(
    Point::new(right_origin_x, 0),
    Size::new(parent_size.width - right_origin_x, parent_size.height),
  );
  GridPartition { first_image, second_image, first_rect, second_rect }
}

fn split_horizontally(
  image: SafeImageView,
  parent_size: Size<u32>,
  step: u32,
  align: u32,
) -> GridPartition {
  let (first_image, second_image) = image.split_horizontally_aligned(align);
  let top_pixel_height = first_image.bounds().size.height;
  debug_assert!(
    top_pixel_height.is_multiple_of(step),
    "aligned horizontal split height must divide cleanly by pass step"
  );
  let bottom_origin_y = top_pixel_height / step;
  let first_rect = Rect::new(Point::new(0, 0), Size::new(parent_size.width, bottom_origin_y));
  let second_rect = Rect::new(
    Point::new(0, bottom_origin_y),
    Size::new(parent_size.width, parent_size.height - bottom_origin_y),
  );
  GridPartition { first_image, second_image, first_rect, second_rect }
}

#[cfg(test)]
#[path = "grid_test.rs"]
mod tests;
