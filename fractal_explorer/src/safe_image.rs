use std::cell::UnsafeCell;

use crate::cartesian_space::{Point, Rect, Size};
use crate::palette::Rgb;

/// An image buffer that allows concurrent writes to disjoint regions.
///
/// # Safety
///
/// This struct is not strictly thread-safe. Safety is achieved only by ensuring that writers (via `SafeImageView`) operate on
/// disjoint regions within the buffer. Concurrent reads are safe only if there are no active writers to the buffer, or if
/// reading partially written data (tearing) is acceptable.
pub struct SafeImage {
  buffer: UnsafeCell<Vec<u32>>,
  size: Size<u32>,
}

#[allow(unsafe_code)]
unsafe impl Send for SafeImage {}
#[allow(unsafe_code)]
unsafe impl Sync for SafeImage {}

impl SafeImage {
  /// Creates a new `SafeImage` with the specified dimensions.
  ///
  /// The buffer is initialized with zeros (black).
  pub fn new(size: Size<u32>) -> Self {
    let buffer_size = size.area() as usize;
    Self { buffer: UnsafeCell::new(vec![0; buffer_size]), size }
  }

  /// Returns a reference to the underlying buffer.
  ///
  /// # Safety
  ///
  /// The underlying data may be modified concurrently by other threads. Reading from this buffer during concurrent writes may
  /// result in tearing.
  #[allow(unsafe_code)]
  pub fn buffer(&self) -> &[u32] {
    unsafe { &*self.buffer.get() }
  }

  pub const fn size(&self) -> Size<u32> {
    self.size
  }

  #[allow(unsafe_code)]
  pub fn as_view(&self) -> SafeImageView {
    let start_ptr = unsafe { (*self.buffer.get()).as_mut_ptr() };
    let bounds = Rect::new(Point::new(0, 0), self.size);
    SafeImageView { start_ptr, stride: self.size.width, bounds }
  }
}

/// A view into a specific rectangular region of a `SafeImage`.
///
/// This struct allows writing to the underlying image buffer. It is designed to be split into smaller, disjoint views to
/// facilitate parallel rendering.
///
/// # Safety
///
/// Methods do not check bounds. Accessing pixels outside the view is potentially undefined behavior.
#[derive(Clone, Copy, Debug)]
pub struct SafeImageView {
  start_ptr: *mut u32,
  stride: u32,
  bounds: Rect<u32>,
}

#[allow(unsafe_code)]
unsafe impl Send for SafeImageView {}
#[allow(unsafe_code)]
unsafe impl Sync for SafeImageView {}

impl SafeImageView {
  pub const fn bounds(&self) -> Rect<u32> {
    self.bounds
  }

  /// Sets the pixel at the specified coordinates to the given color.
  #[allow(unsafe_code)]
  pub fn set_pixel(&self, point: Point<u32>, color: Rgb) {
    let offset = (point.y * self.stride + point.x) as usize;
    let color_val = color.to_u32();
    unsafe {
      *self.start_ptr.add(offset) = color_val;
    }
  }

  /// Returns the pixel at the specified coordinates.
  #[allow(unsafe_code)]
  pub fn get_pixel(&self, point: Point<u32>) -> Rgb {
    let offset = (point.y * self.stride + point.x) as usize;
    unsafe {
      let val = *self.start_ptr.add(offset);
      Rgb::from_u32(val)
    }
  }

  /// Fills a rectangular region with the specified color.
  ///
  /// The region is clipped to the bounds of the view.
  #[allow(unsafe_code)]
  pub fn fill_rect(&self, rect: Rect<u32>, color: Rgb) {
    let Rect { origin: Point { x, y }, size: Size { width, height } } = rect;

    let width = width.min(self.bounds.size.width - x);
    let height = height.min(self.bounds.size.height - y);
    let color_val = color.to_u32();

    let stride = self.stride as usize;
    let mut offset = (y as usize * stride) + x as usize;

    for _ in 0..height {
      unsafe {
        let ptr = self.start_ptr.add(offset);
        std::slice::from_raw_parts_mut(ptr, width as usize).fill(color_val);
      }
      offset += stride;
    }
  }

  pub const fn is_landscape(&self) -> bool {
    self.bounds.size.width >= self.bounds.size.height
  }

  pub const fn split_horizontally(self) -> (Self, Self) {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let h1 = height.div_ceil(2);
    let h2 = height - h1;
    let left = self.sub_image(Rect { origin: Point::new(0, 0), size: Size::new(width, h1) });
    let right = self.sub_image(Rect { origin: Point::new(0, h1), size: Size::new(width, h2) });
    (left, right)
  }

  pub const fn split_vertically(self) -> (Self, Self) {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let w1 = width.div_ceil(2);
    let w2 = width - w1;
    let top = self.sub_image(Rect { origin: Point::new(0, 0), size: Size::new(w1, height) });
    let bottom = self.sub_image(Rect { origin: Point::new(w1, 0), size: Size::new(w2, height) });
    (top, bottom)
  }

  /// Returns a new view with the top `n` rows discarded.
  pub const fn discard_top_rows(self, n: u32) -> Self {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let new_height = height - n;
    self.sub_image(Rect::new(Point::new(0, n), Size::new(width, new_height)))
  }

  /// Returns a new view with the left `n` columns discarded.
  pub const fn discard_left_columns(self, n: u32) -> Self {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let new_width = width - n;
    self.sub_image(Rect::new(Point::new(n, 0), Size::new(new_width, height)))
  }

  /// Creates a sub-view representing a rectangular region within this view.
  ///
  /// The `rect` is relative to the current view's origin.
  #[allow(unsafe_code)]
  const fn sub_image(self, rect: Rect<u32>) -> Self {
    let offset = (rect.origin.y * self.stride + rect.origin.x) as usize;
    let origin = Point::new(self.bounds.origin.x + rect.origin.x, self.bounds.origin.y + rect.origin.y);
    Self { start_ptr: unsafe { self.start_ptr.add(offset) }, stride: self.stride, bounds: Rect::new(origin, rect.size) }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const BLACK: Rgb = Rgb::new(0, 0, 0);
  const RED: Rgb = Rgb::new(255, 0, 0);
  const GREEN: Rgb = Rgb::new(0, 255, 0);
  const BLUE: Rgb = Rgb::new(0, 0, 255);
  const WHITE: Rgb = Rgb::new(255, 255, 255);

  fn image_buffer<const W: usize, const H: usize>(grid: [[u32; W]; H]) -> Vec<u32> {
    grid.into_iter().flatten().collect()
  }

  #[test]
  fn test_split() {
    let size = Size::new(10, 10);
    let image = SafeImage::new(size);
    let view = image.as_view();

    assert!(view.is_landscape());
    let (left, right) = view.split_vertically();

    assert_eq!(left.bounds(), Rect::new(Point::new(0, 0), Size::new(5, 10)));
    assert_eq!(right.bounds(), Rect::new(Point::new(5, 0), Size::new(5, 10)));

    assert!(!right.is_landscape());
    let (top_right, bottom_right) = right.split_horizontally();

    assert_eq!(top_right.bounds(), Rect::new(Point::new(5, 0), Size::new(5, 5)));
    assert_eq!(bottom_right.bounds(), Rect::new(Point::new(5, 5), Size::new(5, 5)));
  }

  #[test]
  fn test_set_pixel() {
    let image = SafeImage::new(Size::new(4, 4));
    let view = image.as_view();

    // Split into quadrants
    let (left, right) = view.split_vertically();
    let (top_left, bottom_left) = left.split_horizontally();
    let (top_right, bottom_right) = right.split_horizontally();

    top_left.set_pixel(Point::new(0, 0), RED);
    top_left.set_pixel(Point::new(1, 1), RED);
    top_right.set_pixel(Point::new(1, 0), GREEN);
    top_right.set_pixel(Point::new(0, 1), GREEN);
    bottom_left.set_pixel(Point::new(0, 0), BLUE);
    bottom_left.set_pixel(Point::new(1, 1), BLUE);
    bottom_right.set_pixel(Point::new(1, 0), WHITE);
    bottom_right.set_pixel(Point::new(0, 1), WHITE);

    let expected = image_buffer([
      [RED.to_u32(), 0, 0, GREEN.to_u32()],
      [0, RED.to_u32(), GREEN.to_u32(), 0],
      [BLUE.to_u32(), 0, 0, WHITE.to_u32()],
      [0, BLUE.to_u32(), WHITE.to_u32(), 0],
    ]);

    assert_eq!(image.buffer(), expected);
  }

  #[test]
  fn test_get_pixel() {
    let image = SafeImage::new(Size::new(4, 4));
    let view = image.as_view();

    view.set_pixel(Point::new(0, 0), RED);
    assert_eq!(view.get_pixel(Point::new(0, 0)), RED);
    assert_eq!(view.get_pixel(Point::new(1, 1)), BLACK);
  }

  #[test]
  fn test_fill_rect() {
    let image = SafeImage::new(Size::new(5, 5));
    let view = image.as_view();

    view.fill_rect(Rect::new(Point::new(1, 1), Size::new(4, 4)), RED);
    view.fill_rect(Rect::new(Point::new(2, 2), Size::new(2, 2)), BLUE);

    let expected = image_buffer([
      [0, 0, 0, 0, 0],
      [0, RED.to_u32(), RED.to_u32(), RED.to_u32(), RED.to_u32()],
      [0, RED.to_u32(), BLUE.to_u32(), BLUE.to_u32(), RED.to_u32()],
      [0, RED.to_u32(), BLUE.to_u32(), BLUE.to_u32(), RED.to_u32()],
      [0, RED.to_u32(), RED.to_u32(), RED.to_u32(), RED.to_u32()],
    ]);

    assert_eq!(image.buffer(), expected);
  }

  #[test]
  fn test_discard() {
    let image = SafeImage::new(Size::new(10, 10));
    let view = image.as_view();

    let bottom = view.discard_top_rows(3);
    assert_eq!(bottom.bounds(), Rect::new(Point::new(0, 3), Size::new(10, 7)));

    let right = bottom.discard_left_columns(4);
    assert_eq!(right.bounds(), Rect::new(Point::new(4, 3), Size::new(6, 7)));
  }
}
