use super::super::pass::{PASSES, PassMask};
use crate::cartesian_space::{Point, Rect, Size};
use crate::safe_image::SafeImageView;

pub type SplitGridHalf<S> = (SafeImageView, Option<Box<S>>);

pub trait GridState: Sized {
  fn grid_size(&self) -> Size<u32>;
  fn pending_cells(&self) -> u64;
  fn active_bounds(&self) -> Rect<u32>;
  fn slice(&self, sub_rect: Rect<u32>) -> Self;
}

pub fn count_grid_remaining_samples<S: GridState>(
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
  let later_samples: u64 = passes.iter_after(pass_index).map(|(_, pass)| pass.samples_remaining(Point::new(0, 0), size)).sum();
  current_samples + later_samples
}

pub fn slice_grid<T: Copy>(cells: &[T], parent_width: u32, sub_rect: Rect<u32>) -> Vec<T> {
  let Rect { origin: Point { x: ox, y: oy }, size } = sub_rect;
  let cell_count = usize::try_from(size.area()).expect("sub-grid area fits in usize");
  let mut sliced = Vec::with_capacity(cell_count);
  let parent_stride = parent_width as usize;
  let sub_width = size.width as usize;

  for row in oy..(oy + size.height) {
    let row_start = (row as usize) * parent_stride + (ox as usize);
    sliced.extend_from_slice(&cells[row_start..row_start + sub_width]);
  }
  sliced
}

struct GridPartition {
  first_image: SafeImageView,
  second_image: SafeImageView,
  first_rect: Rect<u32>,
  second_rect: Option<Rect<u32>>,
}

pub fn split_active_grid<S: GridState>(
  mut image: SafeImageView,
  pass_index: usize,
  passes: PassMask,
  mut state: S,
) -> (SplitGridHalf<S>, Option<SplitGridHalf<S>>) {
  if pass_index == passes.last_pass() && PASSES[pass_index].step == 1 {
    let crop_rect = state.active_bounds();
    if crop_rect.size != image.bounds().size {
      state = state.slice(crop_rect);
      image = image.crop(crop_rect);
    }
  }

  if image.bounds().size.area() <= 1 {
    return ((image, Some(Box::new(state))), None);
  }

  let step = PASSES[pass_index].step;
  let parent_size = state.grid_size();
  let partition = if image.is_landscape() {
    split_vertically(image, parent_size, step)
  } else {
    split_horizontally(image, parent_size, step)
  };

  let first_state = Some(Box::new(state.slice(partition.first_rect)));
  // Coarse splits unaligned with `step` return `None` so the right/bottom sub-view rebuilds from local `(0, 0)`.
  let second_state = partition.second_rect.map(|rect| Box::new(state.slice(rect)));
  ((partition.first_image, first_state), Some((partition.second_image, second_state)))
}

fn split_vertically(image: SafeImageView, parent_size: Size<u32>, step: u32) -> GridPartition {
  let (first_image, second_image) = image.split_vertically();
  let left_pixel_width = first_image.bounds().size.width;
  let first_rect = Rect::new(Point::new(0, 0), Size::new(left_pixel_width.div_ceil(step), parent_size.height));
  let second_rect = (left_pixel_width % step == 0).then(|| {
    let right_origin_x = left_pixel_width / step;
    Rect::new(Point::new(right_origin_x, 0), Size::new(parent_size.width - right_origin_x, parent_size.height))
  });
  GridPartition { first_image, second_image, first_rect, second_rect }
}

fn split_horizontally(image: SafeImageView, parent_size: Size<u32>, step: u32) -> GridPartition {
  let (first_image, second_image) = image.split_horizontally();
  let top_pixel_height = first_image.bounds().size.height;
  let first_rect = Rect::new(Point::new(0, 0), Size::new(parent_size.width, top_pixel_height.div_ceil(step)));
  let second_rect = (top_pixel_height % step == 0).then(|| {
    let bottom_origin_y = top_pixel_height / step;
    Rect::new(Point::new(0, bottom_origin_y), Size::new(parent_size.width, parent_size.height - bottom_origin_y))
  });
  GridPartition { first_image, second_image, first_rect, second_rect }
}
