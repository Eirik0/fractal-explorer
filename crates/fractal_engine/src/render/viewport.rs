use std::num::NonZeroU32;
use std::sync::Arc;

use fractal_core::{CartesianSpace, DIRTY_TILE_SIZE, SafeImage, SafeImageView, Size, ViewportView};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PartitionMode {
  CoarseTileAligned,
  CoarseAlignedWithPixelFallback,
}

#[derive(Debug)]
pub(super) struct ViewportState {
  size: Size<u32>,
  image: Option<Arc<SafeImage>>,
  cartesian_space: CartesianSpace,
}

impl ViewportState {
  pub(super) fn new_space_only(size: Size<u32>, view: ViewportView) -> Self {
    Self { size, image: None, cartesian_space: CartesianSpace::from_view(size, view) }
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

  /// Returns a writable `SafeImage` for the next render: reuses the cached buffer when no active
  /// reader holds a clone (`Arc::strong_count == 1`), or allocates a fresh buffer if an
  /// asynchronous consumer is still reading the previous `Arc<SafeImage>` lock-free outside the
  /// frame mutex.
  pub(super) fn acquire_writable_image(&mut self) -> Arc<SafeImage> {
    let size = self.size;
    let needs_fresh =
      self.image.as_ref().is_none_or(|image| image.size() != size || Arc::strong_count(image) > 1);
    if needs_fresh {
      // Release any previous cached handle before allocating its replacement so RHS evaluation
      // never holds two SafeImage buffers simultaneously on 32-bit Wasm heaps.
      self.image = None;
      self.image = Some(Arc::new(SafeImage::new(size)));
    }
    let image = self.image.as_ref().expect("viewport image initialized");
    debug_assert_eq!(image.size(), size, "allocated SafeImage must match viewport size");
    Arc::clone(image)
  }

  pub(super) fn current_image(&self) -> Arc<SafeImage> {
    Arc::clone(self.image.as_ref().expect("active render stage requires initialized SafeImage"))
  }

  pub(super) fn update_space(&mut self, mutate: impl FnOnce(&mut CartesianSpace)) -> bool {
    let before = self.cartesian_space;
    mutate(&mut self.cartesian_space);
    self.cartesian_space != before
  }
}

pub(super) fn partition_viewport(
  image: &Arc<SafeImage>,
  thread_count: NonZeroU32,
  mode: PartitionMode,
) -> Vec<SafeImageView> {
  let target_threads = usize::try_from(thread_count.get()).expect("u32 fits in usize");
  let mut sub_images = vec![image.as_view()];

  while sub_images.len() < target_threads {
    let Some((index, _)) = sub_images
      .iter()
      .enumerate()
      .filter(|(_, view)| view.can_split_aligned(DIRTY_TILE_SIZE))
      .max_by_key(|(_, view)| view.bounds().size.area())
    else {
      break;
    };
    let (left, right) = sub_images.remove(index).split_longest_axis_aligned(DIRTY_TILE_SIZE);
    sub_images.push(left);
    sub_images.push(right);
  }

  if mode == PartitionMode::CoarseAlignedWithPixelFallback {
    while sub_images.len() < target_threads {
      let (index, _) = sub_images
        .iter()
        .enumerate()
        .max_by_key(|(_, view)| view.bounds().size.area())
        .expect("images vector is empty");
      if sub_images[index].bounds().size.area() <= 1 {
        break;
      }
      let (left, right) = sub_images.remove(index).split_longest_axis();
      sub_images.push(left);
      sub_images.push(right);
    }
  }

  sub_images
}

#[cfg(test)]
#[path = "viewport_test.rs"]
mod tests;
