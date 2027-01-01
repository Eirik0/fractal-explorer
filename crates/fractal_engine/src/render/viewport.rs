use std::num::NonZeroU32;
use std::sync::Arc;

use fractal_core::{
  CartesianSpace,
  DIRTY_TILE_SIZE,
  Rect,
  SafeImage,
  SafeImageView,
  Size,
  ViewportView,
};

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
  /// reader holds a clone (`Arc::get_mut`), calling `clear()` when `clear_pixels` is true or
  /// `reset_tile_metadata()` when `1/4096` overwrites every tile, or allocates a fresh buffer if an
  /// asynchronous consumer is still reading the previous `Arc<SafeImage>` lock-free outside the
  /// frame mutex.
  pub(super) fn acquire_writable_image(&mut self, clear_pixels: bool) -> Arc<SafeImage> {
    let size = self.size;
    if let Some(cached) = self.image.as_mut()
      && cached.size() == size
      && let Some(exclusive) = Arc::get_mut(cached)
    {
      if clear_pixels {
        exclusive.clear();
      } else {
        exclusive.reset_tile_metadata();
      }
      return Arc::clone(cached);
    }
    // Release any previous cached handle before allocating its replacement so RHS evaluation
    // never holds two SafeImage buffers simultaneously on 32-bit Wasm heaps.
    self.image = None;
    let fresh = Arc::new(SafeImage::new(size));
    self.image = Some(Arc::clone(&fresh));
    fresh
  }

  /// Shifts the cached `SafeImage` by `(dx, dy)` backing pixels when an image of matching size
  /// exists (reusing in place via `Arc::get_mut`, or copying shifted pixels lock-free when an
  /// async reader holds a clone), returning `None` if no matching image exists yet.
  pub(super) fn acquire_shifted_image(
    &mut self,
    dx: i32,
    dy: i32,
    valid_bounds: Rect<u32>,
  ) -> Option<Arc<SafeImage>> {
    let size = self.size;
    let cached = self.image.as_mut()?;
    if cached.size() != size {
      return None;
    }
    if let Some(exclusive) = Arc::get_mut(cached) {
      exclusive.shift_in_place(dx, dy, valid_bounds);
      return Some(Arc::clone(cached));
    }
    let shifted = Arc::new(SafeImage::new_shifted_from(cached, dx, dy, valid_bounds));
    self.image = Some(Arc::clone(&shifted));
    Some(shifted)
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

/// Partitions `regions` across up to `thread_count` workers, returning `(assigned_views,
/// queued_rects)` where `assigned_views.len() <= thread_count` so low-thread hosts (`wasm-single`)
/// never exceed their worker slot count when diagonal pans produce multiple exposed strips.
pub(super) fn partition_regions(
  image: &Arc<SafeImage>,
  regions: &[Rect<u32>],
  thread_count: NonZeroU32,
  mode: PartitionMode,
) -> (Vec<SafeImageView>, Vec<Rect<u32>>) {
  assert!(!regions.is_empty(), "partition_regions requires at least one exposed region");
  let target_threads = usize::try_from(thread_count.get()).expect("u32 fits in usize");
  let mut ordered = regions.to_vec();
  ordered.sort_by_key(|rect| std::cmp::Reverse(rect.size.area()));
  let queued = ordered.split_off(target_threads.min(ordered.len()));

  let alignments: &[u32] = match mode {
    PartitionMode::CoarseTileAligned => &[DIRTY_TILE_SIZE],
    PartitionMode::CoarseAlignedWithPixelFallback => &[DIRTY_TILE_SIZE, 1],
  };
  let mut sub_images: Vec<SafeImageView> =
    ordered.into_iter().map(|rect| image.as_view().crop(rect)).collect();

  for &align in alignments {
    while sub_images.len() < target_threads {
      let Some((index, _)) = sub_images
        .iter()
        .enumerate()
        .filter(|(_, view)| view.can_split(align))
        .max_by_key(|(_, view)| view.bounds().size.area())
      else {
        break;
      };
      let (left, right) = sub_images.remove(index).split_longest_axis(align);
      sub_images.push(left);
      sub_images.push(right);
    }
  }

  (sub_images, queued)
}

#[cfg(test)]
#[path = "viewport_test.rs"]
mod tests;
