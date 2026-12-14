use std::num::NonZeroU32;
use std::sync::Arc;

use fractal_core::{CartesianSpace, Point, Rect, SafeImage, SafeImageView, Size};

use super::frame::SplitLine;

pub(super) const INITIAL_BOUNDS: Rect<f64> = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
pub(super) const ZOOM_SENSITIVITY: f64 = 0.001;

#[derive(Debug)]
pub(super) struct ViewportState {
  size: Size<u32>,
  image: Option<Arc<SafeImage>>,
  cartesian_space: CartesianSpace,
}

impl ViewportState {
  pub(super) fn new_space_only(size: Size<u32>) -> Self {
    Self { size, image: None, cartesian_space: CartesianSpace::new(size, INITIAL_BOUNDS) }
  }

  pub(super) fn allocated_image_size(&self) -> Option<Size<u32>> {
    self.image.as_ref().map(|image| image.size())
  }

  pub(super) const fn cartesian_space(&self) -> CartesianSpace {
    self.cartesian_space
  }

  pub(super) fn set_space_size(&mut self, size: Size<u32>) {
    if self.size != size {
      self.size = size;
      self.image = None;
      self.cartesian_space.set_image_size(size);
    }
  }

  pub(super) fn ensure_image(&mut self) -> Arc<SafeImage> {
    let size = self.size;
    let image = self.image.get_or_insert_with(|| Arc::new(SafeImage::new(size)));
    debug_assert_eq!(image.size(), size, "allocated SafeImage must match viewport size");
    Arc::clone(image)
  }

  pub(super) fn update_space(&mut self, mutate: impl FnOnce(&mut CartesianSpace)) -> bool {
    let before = self.cartesian_space;
    mutate(&mut self.cartesian_space);
    self.cartesian_space != before
  }

  #[cfg(test)]
  pub(super) fn new_with_image(size: Size<u32>) -> Self {
    Self {
      size,
      image: Some(Arc::new(SafeImage::new(size))),
      cartesian_space: CartesianSpace::new(size, INITIAL_BOUNDS),
    }
  }

  #[cfg(test)]
  pub(super) const fn image(&self) -> Option<&Arc<SafeImage>> {
    self.image.as_ref()
  }
}

pub(super) fn partition_viewport(
  image: &Arc<SafeImage>,
  thread_count: NonZeroU32,
) -> (Vec<SafeImageView>, Vec<SplitLine>) {
  let target_threads = usize::try_from(thread_count.get()).expect("u32 fits in usize");
  let mut sub_images = vec![image.as_view()];
  let mut initial_splits = Vec::with_capacity(target_threads.saturating_sub(1));

  while sub_images.len() < target_threads {
    let (index, _) = sub_images
      .iter()
      .enumerate()
      .max_by_key(|(_, img)| img.bounds().size.area())
      .expect("images vector is empty");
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

#[cfg(test)]
#[path = "viewport_test.rs"]
mod tests;
