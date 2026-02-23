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

  #[allow(unsafe_code)]
  pub fn draw_pixel(&self, point: Point<u32>, color: Rgb) {
    if point.x >= self.bounds.size.width || point.y >= self.bounds.size.height {
      return;
    }
    let offset = (point.y * self.stride + point.x) as usize;
    let val = color.to_u32();
    unsafe {
      *self.start_ptr.add(offset) = val;
    }
  }

  // TODO fill_rect

  /// Splits the view into two halves based on aspect ratio.
  pub const fn split(&self) -> (Self, Self) {
    // TODO: handle the case where the image is too small to split (1x1)
    // Prefer splitting vertically
    if self.bounds.size.width >= self.bounds.size.height { self.split_vertically() } else { self.split_horizontally() }
  }

  const fn split_horizontally(&self) -> (Self, Self) {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let h1 = height.div_ceil(2);
    let h2 = height - h1;
    let left = self.sub_image(Rect { origin: Point::new(0, 0), size: Size::new(width, h1) });
    let right = self.sub_image(Rect { origin: Point::new(0, h1), size: Size::new(width, h2) });
    (left, right)
  }

  const fn split_vertically(&self) -> (Self, Self) {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let w1 = width.div_ceil(2);
    let w2 = width - w1;
    let top = self.sub_image(Rect { origin: Point::new(0, 0), size: Size::new(w1, height) });
    let bottom = self.sub_image(Rect { origin: Point::new(w1, 0), size: Size::new(w2, height) });
    (top, bottom)
  }

  /// Creates a sub-view representing a rectangular region within this view.
  ///
  /// The `rect` is relative to the current view's origin.
  #[allow(unsafe_code)]
  const fn sub_image(&self, rect: Rect<u32>) -> Self {
    let offset = (rect.origin.y * self.stride + rect.origin.x) as usize;
    Self {
      start_ptr: unsafe { self.start_ptr.add(offset) },
      stride: self.stride,
      bounds: Rect::new(Point::new(self.bounds.origin.x + rect.origin.x, self.bounds.origin.y + rect.origin.y), rect.size),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_split() {
    let size = Size::new(10, 10);
    let image = SafeImage::new(size);
    let view = image.as_view();

    let (left, right) = view.split(); // vertical

    assert_eq!(left.bounds(), Rect::new(Point::new(0, 0), Size::new(5, 10)));
    assert_eq!(right.bounds(), Rect::new(Point::new(5, 0), Size::new(5, 10)));

    let (top_right, bottom_right) = right.split(); // horizontal

    assert_eq!(top_right.bounds(), Rect::new(Point::new(5, 0), Size::new(5, 5)));
    assert_eq!(bottom_right.bounds(), Rect::new(Point::new(5, 5), Size::new(5, 5)));
  }

  #[test]
  fn test_draw_pixel() {
    let image = SafeImage::new(Size::new(4, 4));
    let view = image.as_view();

    // Split into quadrants
    let (left, right) = view.split(); // horizontal
    let (top_left, bottom_left) = left.split(); // vertical
    let (top_right, bottom_right) = right.split(); // vertical

    let red = Rgb::new(255, 0, 0);
    let green = Rgb::new(0, 255, 0);
    let blue = Rgb::new(0, 0, 255);
    let white = Rgb::new(255, 255, 255);

    top_left.draw_pixel(Point::new(0, 0), red);
    top_left.draw_pixel(Point::new(1, 1), red);
    top_right.draw_pixel(Point::new(1, 0), green);
    top_right.draw_pixel(Point::new(0, 1), green);
    bottom_left.draw_pixel(Point::new(0, 0), blue);
    bottom_left.draw_pixel(Point::new(1, 1), blue);
    bottom_right.draw_pixel(Point::new(1, 0), white);
    bottom_right.draw_pixel(Point::new(0, 1), white);

    let expected = [
      [red.to_u32(), 0, 0, green.to_u32()], // line break
      [0, red.to_u32(), green.to_u32(), 0],
      [blue.to_u32(), 0, 0, white.to_u32()],
      [0, blue.to_u32(), white.to_u32(), 0],
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();

    assert_eq!(image.buffer(), expected);
  }

  #[test]
  fn test_draw_pixel_out_of_bounds() {
    let image = SafeImage::new(Size::new(2, 2));
    let view = image.as_view();

    view.draw_pixel(Point::new(2, 0), Rgb::new(255, 0, 0));
    view.draw_pixel(Point::new(0, 2), Rgb::new(255, 0, 0));

    assert_eq!(image.buffer(), vec![0, 0, 0, 0]);
  }
}
