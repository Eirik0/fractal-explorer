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

  let first_image = viewport.acquire_writable_image();
  assert_eq!(first_image.size(), initial_size);
  assert_eq!(viewport.allocated_image_size(), Some(initial_size));

  // While `first_image` is still held by an external reader (`strong_count > 1`), acquiring a
  // writable image allocates a fresh buffer (copy-on-contention).
  let contended_image = viewport.acquire_writable_image();
  assert!(!Arc::ptr_eq(&first_image, &contended_image));

  // Once the external handle drops (`strong_count == 1`), acquiring reuses the cached buffer.
  let contended_ptr = Arc::as_ptr(&contended_image);
  drop(contended_image);
  let reused_image = viewport.acquire_writable_image();
  assert_eq!(Arc::as_ptr(&reused_image), contended_ptr);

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

  let reallocated = viewport.acquire_writable_image();
  assert_eq!(reallocated.size(), resized);
  assert!(!Arc::ptr_eq(&reused_image, &reallocated));

  // Even if `viewport.size` diverges while `viewport.image` holds the sole strong reference,
  // `acquire_writable_image` must release the old buffer completely (`Weak::upgrade() == None`).
  let stale_weak = Arc::downgrade(&reallocated);
  drop(reallocated);
  assert_eq!(stale_weak.strong_count(), 1);
  viewport.size = Size::new(16, 12);
  let shrunk = viewport.acquire_writable_image();
  assert_eq!(shrunk.size(), Size::new(16, 12));
  assert!(stale_weak.upgrade().is_none());
}

#[test]
fn partition_viewport_splits_largest_region_and_clamps_on_tiny_images() {
  let image = Arc::new(SafeImage::new(Size::new(16, 8)));
  let views = partition_viewport(&image, non_zero(4));
  assert_eq!(views.len(), 4);
  let total_area: u64 = views.iter().map(|view| view.bounds().size.area()).sum();
  assert_eq!(total_area, 128);

  let tiny = Arc::new(SafeImage::new(Size::new(2, 1)));
  let tiny_views = partition_viewport(&tiny, non_zero(8));
  assert_eq!(tiny_views.len(), 2);
  assert_eq!(tiny_views[0].bounds(), Rect::new(Point::new(0, 0), Size::new(1, 1)));
  assert_eq!(tiny_views[1].bounds(), Rect::new(Point::new(1, 0), Size::new(1, 1)));

  let single = Arc::new(SafeImage::new(Size::new(1, 1)));
  let single_views = partition_viewport(&single, non_zero(4));
  assert_eq!(single_views.len(), 1);
  assert_eq!(single_views[0].bounds(), Rect::new(Point::new(0, 0), Size::new(1, 1)));
}
