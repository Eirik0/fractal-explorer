use fractal_core::{Point, Rect, ViewTransform};

use super::*;
use crate::fractals::Fractal;

fn non_zero(value: u32) -> NonZeroU32 {
  NonZeroU32::new(value).unwrap()
}

#[test]
fn lazy_image_allocation_and_resize_invalidation_preserve_space_center() {
  let initial_size = Size::new(32, 24);
  let initial_view = Fractal::Mandelbrot.default_view();
  let mut viewport = ViewportState::new_space_only(initial_size, initial_view);
  assert_eq!(viewport.allocated_image_size(), None);
  assert!(viewport.image.is_none());

  let first_image = viewport.acquire_writable_image(false);
  assert_eq!(first_image.size(), initial_size);
  assert_eq!(viewport.allocated_image_size(), Some(initial_size));

  // While `first_image` is still held by an external reader (`strong_count > 1`), acquiring a
  // writable image allocates a fresh buffer (copy-on-contention).
  let contended_image = viewport.acquire_writable_image(false);
  assert!(!Arc::ptr_eq(&first_image, &contended_image));

  // Paint a pixel, then drop the external handle (`strong_count == 1`): reusing with
  // `clear_pixels = false` preserves buffer memory while resetting tile metadata; `clear_pixels =
  // true` zeroes all pixels to alpha = 0.
  let view = contended_image.as_view();
  view.set_pixel(Point::new(0, 0), fractal_core::Rgb::WHITE, &view.dirty_batch(1));
  let contended_ptr = Arc::as_ptr(&contended_image);
  drop(view);
  drop(contended_image);
  let reused_zero_clear = viewport.acquire_writable_image(false);
  assert_eq!(Arc::as_ptr(&reused_zero_clear), contended_ptr);
  assert_eq!(reused_zero_clear.pixels().next(), Some(fractal_core::Rgb::WHITE.to_u32()));
  drop(reused_zero_clear);

  let reused_image = viewport.acquire_writable_image(true);
  assert_eq!(Arc::as_ptr(&reused_image), contended_ptr);
  assert_eq!(reused_image.pixels().next(), Some(0));

  // Same-dimension resize leaves the allocated SafeImage untouched.
  viewport.set_space_size(initial_size);
  assert!(Arc::ptr_eq(&reused_image, viewport.image.as_ref().unwrap()));

  // Changing dimensions drops the stale image while preserving the complex viewport center.
  let resized = Size::new(64, 48);
  viewport.set_space_size(resized);
  assert_eq!(viewport.allocated_image_size(), None);
  assert!((viewport.cartesian_space().transform_x(32.0) - initial_view.center.x).abs() < 1e-12);
  assert!((viewport.cartesian_space().transform_y(24.0) - initial_view.center.y).abs() < 1e-12);

  assert!(!viewport.update_space(|space| {
    space.transform_view(ViewTransform::default());
  }));
  assert!(viewport.update_space(|space| {
    space
      .transform_view(ViewTransform { offset: Point::new(-4.0, 2.0), ..ViewTransform::default() });
  }));

  let reallocated = viewport.acquire_writable_image(false);
  assert_eq!(reallocated.size(), resized);
  assert!(!Arc::ptr_eq(&reused_image, &reallocated));

  // Even if `viewport.size` diverges while `viewport.image` holds the sole strong reference,
  // `acquire_writable_image` must release the old buffer completely (`Weak::upgrade() == None`).
  let stale_weak = Arc::downgrade(&reallocated);
  drop(reallocated);
  assert_eq!(stale_weak.strong_count(), 1);
  viewport.size = Size::new(16, 12);
  let shrunk = viewport.acquire_writable_image(false);
  assert_eq!(shrunk.size(), Size::new(16, 12));
  assert!(stale_weak.upgrade().is_none());
}

#[test]
fn partition_viewport_splits_largest_region_and_clamps_on_tiny_images() {
  let image = Arc::new(SafeImage::new(Size::new(16, 8)));
  let full = Rect::new(Point::new(0, 0), image.size());
  let empty_queued: [Rect<u32>; 0] = [];
  let (coarse_small, queued_small) =
    partition_regions(&image, &[full], non_zero(4), PartitionMode::CoarseTileAligned);
  assert_eq!(queued_small, empty_queued);
  assert_eq!(coarse_small.len(), 1);
  assert_eq!(coarse_small[0].bounds(), Rect::new(Point::new(0, 0), Size::new(16, 8)));

  let (views, queued_views) =
    partition_regions(&image, &[full], non_zero(4), PartitionMode::CoarseAlignedWithPixelFallback);
  assert_eq!(queued_views, empty_queued);
  assert_eq!(views.len(), 4);
  let total_area: u64 = views.iter().map(|view| view.bounds().size.area()).sum();
  assert_eq!(total_area, 128);

  // On viewport sizes with >= thread_count 64x64 tiles, both modes produce the exact same
  // tile-aligned partition grid so Tier 1 and Tier 2 reuse identical initial seams.
  let normal = Arc::new(SafeImage::new(Size::new(320, 200)));
  let normal_full = Rect::new(Point::new(0, 0), normal.size());
  let (tier1_views, _) =
    partition_regions(&normal, &[normal_full], non_zero(4), PartitionMode::CoarseTileAligned);
  let tier1: Vec<_> = tier1_views.into_iter().map(|view| view.bounds()).collect();
  let (tier2_views, _) = partition_regions(
    &normal,
    &[normal_full],
    non_zero(4),
    PartitionMode::CoarseAlignedWithPixelFallback,
  );
  let tier2: Vec<_> = tier2_views.into_iter().map(|view| view.bounds()).collect();
  assert_eq!(tier1, tier2);
  assert_eq!(tier1.len(), 4);
  assert!(tier1.iter().all(|rect| {
    rect.origin.x.is_multiple_of(DIRTY_TILE_SIZE) && rect.origin.y.is_multiple_of(DIRTY_TILE_SIZE)
  }));

  // When exposed regions exceed thread_count (e.g. diagonal pan on 1 thread), largest regions run
  // first and remaining regions queue cleanly without panicking.
  let regions = [
    Rect::new(Point::new(0, 0), Size::new(320, 20)),
    Rect::new(Point::new(0, 20), Size::new(20, 180)),
    Rect::new(Point::new(20, 20), Size::new(10, 10)),
  ];
  let (assigned, queued) =
    partition_regions(&normal, &regions, non_zero(1), PartitionMode::CoarseTileAligned);
  assert_eq!(assigned.len(), 1);
  assert_eq!(assigned[0].bounds(), regions[0]);
  assert_eq!(queued.len(), 2);

  let tiny = Arc::new(SafeImage::new(Size::new(2, 1)));
  let tiny_full = Rect::new(Point::new(0, 0), tiny.size());
  let (tiny_views, _) = partition_regions(
    &tiny,
    &[tiny_full],
    non_zero(8),
    PartitionMode::CoarseAlignedWithPixelFallback,
  );
  assert_eq!(tiny_views.len(), 2);
  assert_eq!(tiny_views[0].bounds(), Rect::new(Point::new(0, 0), Size::new(1, 1)));
  assert_eq!(tiny_views[1].bounds(), Rect::new(Point::new(1, 0), Size::new(1, 1)));

  let single = Arc::new(SafeImage::new(Size::new(1, 1)));
  let single_full = Rect::new(Point::new(0, 0), single.size());
  let (single_views, _) = partition_regions(
    &single,
    &[single_full],
    non_zero(4),
    PartitionMode::CoarseAlignedWithPixelFallback,
  );
  assert_eq!(single_views.len(), 1);
  assert_eq!(single_views[0].bounds(), Rect::new(Point::new(0, 0), Size::new(1, 1)));
}
