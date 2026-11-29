use super::super::pass::{FINAL_PASS_INDEX, PASSES};
use crate::cartesian_space::{Point, Rect, Size};
use crate::safe_image::SafeImageView;

pub type SplitGridHalf<S> = (SafeImageView, Option<Box<S>>);

pub fn count_grid_remaining_samples<S>(
  size: Size<u32>,
  pass_index: usize,
  state: Option<&S>,
  pending_cells: impl Fn(&S) -> u64,
) -> u64 {
  let current_pass = PASSES[pass_index];
  let current_samples = state.map_or_else(
    || current_pass.samples_remaining(Point::new(0, 0), size),
    |current| pending_cells(current) * current_pass.samples_per_pixel(),
  );
  let later_samples: u64 = PASSES[pass_index + 1..].iter().map(|pass| pass.samples_remaining(Point::new(0, 0), size)).sum();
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

pub fn split_active_grid<S>(
  mut image: SafeImageView,
  pass_index: usize,
  mut state: S,
  grid_size: impl Fn(&S) -> Size<u32>,
  active_bounds: impl Fn(&S) -> Rect<u32>,
  slice: impl Fn(&S, Rect<u32>) -> S,
) -> (SplitGridHalf<S>, Option<SplitGridHalf<S>>) {
  if pass_index == FINAL_PASS_INDEX {
    let crop_rect = active_bounds(&state);
    if crop_rect.size != image.bounds().size {
      state = slice(&state, crop_rect);
      image = image.crop(crop_rect);
    }
  }

  if image.bounds().size.area() <= 1 {
    return ((image, Some(Box::new(state))), None);
  }

  let step = PASSES[pass_index].step;
  let parent_size = grid_size(&state);
  let (first_image, second_image, first_rect, second_rect) = if image.is_landscape() {
    split_vertically(image, parent_size, step)
  } else {
    split_horizontally(image, parent_size, step)
  };

  let first_state = Some(Box::new(slice(&state, first_rect)));
  let second_state = second_rect.map(|rect| Box::new(slice(&state, rect)));
  ((first_image, first_state), Some((second_image, second_state)))
}

fn split_vertically(
  image: SafeImageView,
  parent_size: Size<u32>,
  step: u32,
) -> (SafeImageView, SafeImageView, Rect<u32>, Option<Rect<u32>>) {
  let (left, right) = image.split_vertically();
  let left_pixel_width = left.bounds().size.width;
  let left_rect = Rect::new(Point::new(0, 0), Size::new(left_pixel_width.div_ceil(step), parent_size.height));
  let right_rect = (left_pixel_width % step == 0).then(|| {
    let right_origin_x = left_pixel_width / step;
    Rect::new(Point::new(right_origin_x, 0), Size::new(parent_size.width - right_origin_x, parent_size.height))
  });
  (left, right, left_rect, right_rect)
}

fn split_horizontally(
  image: SafeImageView,
  parent_size: Size<u32>,
  step: u32,
) -> (SafeImageView, SafeImageView, Rect<u32>, Option<Rect<u32>>) {
  let (top, bottom) = image.split_horizontally();
  let top_pixel_height = top.bounds().size.height;
  let top_rect = Rect::new(Point::new(0, 0), Size::new(parent_size.width, top_pixel_height.div_ceil(step)));
  let bottom_rect = (top_pixel_height % step == 0).then(|| {
    let bottom_origin_y = top_pixel_height / step;
    Rect::new(Point::new(0, bottom_origin_y), Size::new(parent_size.width, parent_size.height - bottom_origin_y))
  });
  (top, bottom, top_rect, bottom_rect)
}

#[cfg(test)]
pub(super) mod test_utils {
  use std::collections::VecDeque;
  use std::sync::Arc;
  use std::sync::atomic::Ordering;

  use super::super::super::config::{RenderConfig, RenderStrategy};
  use super::super::sampler::{TaskControl, interrupt};
  use super::super::{RenderResult, RenderTask, RenderWork};
  use crate::cartesian_space::{CartesianSpace, Rect, Size};
  use crate::safe_image::SafeImage;
  use crate::thread_worker::Task;

  pub fn render_complete_with_strategy(
    size: Size<u32>,
    bounds: Rect<f64>,
    config: &RenderConfig,
    strategy: RenderStrategy,
  ) -> Vec<u32> {
    let image = Arc::new(SafeImage::new(size));
    let cartesian_space = CartesianSpace::new(size, bounds);
    let work = RenderWork::new(image.as_view(), strategy);
    let control = Arc::new(TaskControl::new(work.count_remaining_samples(), size.area() > 1));
    let mut cfg = config.clone();
    cfg.strategy = strategy;

    let result = RenderTask { config: cfg, work, cartesian_space, control: Arc::clone(&control) }.run();
    assert!(matches!(result, RenderResult::Complete));
    assert_eq!(control.samples_remaining.load(Ordering::Relaxed), 0);
    image.pixels().collect()
  }

  pub fn run_with_forced_splits(config: &RenderConfig, cartesian_space: CartesianSpace, initial_work: RenderWork) {
    let mut queue = VecDeque::from([(initial_work, 0_u8)]);

    while let Some((work, split_depth)) = queue.pop_front() {
      let can_split = work.image().bounds().size.area() > 1;
      let control = Arc::new(TaskControl::new(work.count_remaining_samples(), can_split));
      if can_split && split_depth < 3 {
        control.interrupt_flag.store(interrupt::SPLIT, Ordering::SeqCst);
      }

      let task = RenderTask { config: config.clone(), work, cartesian_space, control: Arc::clone(&control) };
      match task.run() {
        RenderResult::Complete => assert_eq!(control.samples_remaining.load(Ordering::Relaxed), 0),
        RenderResult::Split { split } => {
          queue.push_back((split.left_work, split_depth + 1));
          if let Some(right_work) = split.right_work {
            queue.push_back((right_work, split_depth + 1));
          }
        }
        RenderResult::Cancelled => panic!("unexpected cancel"),
      }
    }
  }
}
