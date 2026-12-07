use std::sync::Arc;

use fractal_core::{CartesianSpace, Point, Rect, SafeImage, SafeImageView, Size};

use super::frame::SplitLine;

pub const INITIAL_BOUNDS: Rect<f64> = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
pub const ZOOM_SENSITIVITY: f64 = 0.001;

#[derive(Debug)]
pub struct ViewportState {
  image: Arc<SafeImage>,
  cartesian_space: CartesianSpace,
}

impl ViewportState {
  #[must_use]
  pub fn new(size: Size<u32>) -> Self {
    Self { image: Arc::new(SafeImage::new(size)), cartesian_space: CartesianSpace::new(size, INITIAL_BOUNDS) }
  }

  #[inline]
  #[must_use]
  pub const fn image(&self) -> &Arc<SafeImage> {
    &self.image
  }

  #[inline]
  #[must_use]
  pub const fn cartesian_space(&self) -> CartesianSpace {
    self.cartesian_space
  }

  pub fn set_space_size(&mut self, size: Size<u32>) {
    self.cartesian_space.set_image_size(size);
  }

  pub fn realloc_image_if_needed(&mut self) {
    let target_size = self.cartesian_space.image_size();
    if self.image.size() != target_size {
      self.image = Arc::new(SafeImage::new(target_size));
    }
  }

  pub fn update_space(&mut self, mutate: impl FnOnce(&mut CartesianSpace)) -> bool {
    let before = self.cartesian_space;
    mutate(&mut self.cartesian_space);
    self.cartesian_space != before
  }
}

#[must_use]
pub fn partition_viewport(image: &Arc<SafeImage>, thread_count: usize) -> (Vec<SafeImageView>, Vec<SplitLine>) {
  let mut sub_images = vec![image.as_view()];
  let mut initial_splits = Vec::with_capacity(thread_count.saturating_sub(1));

  while sub_images.len() < thread_count {
    let (index, _) =
      sub_images.iter().enumerate().max_by_key(|(_, img)| img.bounds().size.area()).expect("images vector is empty");
    if sub_images[index].bounds().size.area() <= 1 {
      break;
    }
    let (left, right) = sub_images.remove(index).split_longest_axis();
    initial_splits.push(SplitLine::between(left.bounds(), right.bounds()));
    sub_images.push(left);
    sub_images.push(right);
  }

  (sub_images, initial_splits)
}
