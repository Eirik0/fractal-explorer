use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::cartesian_space::{Point, Rect, Size};
use crate::palette::Rgb;

/// A lock-free image buffer backed by `AtomicU32` pixels for concurrent disjoint-region rendering and streaming.
#[derive(Debug)]
pub struct SafeImage {
  buffer: Box<[AtomicU32]>,
  size: Size<u32>,
}

impl SafeImage {
  /// Creates a new `SafeImage` with the specified dimensions, initialized with zeros (black).
  pub fn new(size: Size<u32>) -> Self {
    assert!(size.width > 0 && size.height > 0, "image dimensions must be non-zero");
    let buffer_size = usize::try_from(size.area()).expect("image area fits in usize");
    let buffer = (0..buffer_size).map(|_| AtomicU32::new(0)).collect::<Vec<_>>().into_boxed_slice();
    Self { buffer, size }
  }

  pub fn buffer(&self) -> &[AtomicU32] {
    &self.buffer
  }

  pub const fn size(&self) -> Size<u32> {
    self.size
  }

  pub fn as_view(self: &Arc<Self>) -> SafeImageView {
    let bounds = Rect::new(Point::new(0, 0), self.size);
    SafeImageView { image: Arc::clone(self), start_offset: 0, stride: self.size.width as usize, bounds }
  }
}

/// A view into a rectangular sub-region of a `SafeImage`.
///
/// Designed to be split into strictly disjoint sub-views so multiple worker threads can write in parallel without locks.
#[derive(Clone, Debug)]
pub struct SafeImageView {
  image: Arc<SafeImage>,
  start_offset: usize,
  stride: usize,
  bounds: Rect<u32>,
}

impl SafeImageView {
  pub const fn bounds(&self) -> Rect<u32> {
    self.bounds
  }

  /// Sets the pixel at the view-local coordinates to the given color.
  pub fn set_pixel(&self, point: Point<u32>, color: Rgb) {
    let index = self.start_offset + (point.y as usize) * self.stride + (point.x as usize);
    self.image.buffer[index].store(color.to_u32(), Ordering::Relaxed);
  }

  /// Returns the pixel at the view-local coordinates.
  pub fn get_pixel(&self, point: Point<u32>) -> Rgb {
    let index = self.start_offset + (point.y as usize) * self.stride + (point.x as usize);
    Rgb::from_u32(self.image.buffer[index].load(Ordering::Relaxed))
  }

  /// Fills a rectangular region (in view-local coordinates) with the specified color, clipped to the view bounds.
  pub fn fill_rect(&self, rect: Rect<u32>, color: Rgb) {
    let Rect { origin: Point { x, y }, size: Size { width, height } } = rect;

    let width = width.min(self.bounds.size.width.saturating_sub(x)) as usize;
    let height = height.min(self.bounds.size.height.saturating_sub(y)) as usize;
    if width == 0 || height == 0 {
      return;
    }
    let color_val = color.to_u32();

    let mut offset = self.start_offset + (y as usize) * self.stride + (x as usize);
    for _ in 0..height {
      for pixel in &self.image.buffer[offset..offset + width] {
        pixel.store(color_val, Ordering::Relaxed);
      }
      offset += self.stride;
    }
  }

  pub const fn is_landscape(&self) -> bool {
    self.bounds.size.width >= self.bounds.size.height
  }

  pub fn split_horizontally(self) -> (Self, Self) {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let h1 = height.div_ceil(2);
    let h2 = height - h1;
    let top = self.sub_image_cloned(Rect { origin: Point::new(0, 0), size: Size::new(width, h1) });
    let bottom = self.into_sub_image(Rect { origin: Point::new(0, h1), size: Size::new(width, h2) });
    (top, bottom)
  }

  pub fn split_vertically(self) -> (Self, Self) {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let w1 = width.div_ceil(2);
    let w2 = width - w1;
    let left = self.sub_image_cloned(Rect { origin: Point::new(0, 0), size: Size::new(w1, height) });
    let right = self.into_sub_image(Rect { origin: Point::new(w1, 0), size: Size::new(w2, height) });
    (left, right)
  }

  /// Returns a new view with the top `n` rows discarded.
  pub fn discard_top_rows(self, n: u32) -> Self {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let new_height = height - n;
    self.into_sub_image(Rect::new(Point::new(0, n), Size::new(width, new_height)))
  }

  /// Returns a new view with the left `n` columns discarded.
  pub fn discard_left_columns(self, n: u32) -> Self {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let new_width = width - n;
    self.into_sub_image(Rect::new(Point::new(n, 0), Size::new(new_width, height)))
  }

  fn sub_image_cloned(&self, rect: Rect<u32>) -> Self {
    let offset = (rect.origin.y as usize) * self.stride + (rect.origin.x as usize);
    let origin = Point::new(self.bounds.origin.x + rect.origin.x, self.bounds.origin.y + rect.origin.y);
    Self {
      image: Arc::clone(&self.image),
      start_offset: self.start_offset + offset,
      stride: self.stride,
      bounds: Rect::new(origin, rect.size),
    }
  }

  fn into_sub_image(self, rect: Rect<u32>) -> Self {
    let offset = (rect.origin.y as usize) * self.stride + (rect.origin.x as usize);
    let origin = Point::new(self.bounds.origin.x + rect.origin.x, self.bounds.origin.y + rect.origin.y);
    Self {
      image: self.image,
      start_offset: self.start_offset + offset,
      stride: self.stride,
      bounds: Rect::new(origin, rect.size),
    }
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

  fn snapshot(image: &SafeImage) -> Vec<u32> {
    image.buffer().iter().map(|p| p.load(Ordering::Relaxed)).collect()
  }

  #[test]
  fn test_split() {
    let size = Size::new(10, 10);
    let image = Arc::new(SafeImage::new(size));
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
    let image = Arc::new(SafeImage::new(Size::new(4, 4)));
    let view = image.as_view();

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

    assert_eq!(snapshot(&image), expected);
  }

  #[test]
  fn test_get_pixel() {
    let image = Arc::new(SafeImage::new(Size::new(4, 4)));
    let view = image.as_view();

    view.set_pixel(Point::new(0, 0), RED);
    assert_eq!(view.get_pixel(Point::new(0, 0)), RED);
    assert_eq!(view.get_pixel(Point::new(1, 1)), BLACK);
  }

  #[test]
  fn test_fill_rect_and_out_of_bounds_clipping() {
    let image = Arc::new(SafeImage::new(Size::new(5, 5)));
    let view = image.as_view();

    view.fill_rect(Rect::new(Point::new(1, 1), Size::new(4, 4)), RED);
    view.fill_rect(Rect::new(Point::new(2, 2), Size::new(2, 2)), BLUE);
    view.fill_rect(Rect::new(Point::new(10, 10), Size::new(4, 4)), GREEN);

    let expected = image_buffer([
      [0, 0, 0, 0, 0],
      [0, RED.to_u32(), RED.to_u32(), RED.to_u32(), RED.to_u32()],
      [0, RED.to_u32(), BLUE.to_u32(), BLUE.to_u32(), RED.to_u32()],
      [0, RED.to_u32(), BLUE.to_u32(), BLUE.to_u32(), RED.to_u32()],
      [0, RED.to_u32(), RED.to_u32(), RED.to_u32(), RED.to_u32()],
    ]);

    assert_eq!(snapshot(&image), expected);
  }

  #[test]
  fn test_discard() {
    let image = Arc::new(SafeImage::new(Size::new(10, 10)));
    let view = image.as_view();

    let bottom = view.discard_top_rows(3);
    assert_eq!(bottom.bounds(), Rect::new(Point::new(0, 3), Size::new(10, 7)));

    let right = bottom.discard_left_columns(4);
    assert_eq!(right.bounds(), Rect::new(Point::new(4, 3), Size::new(6, 7)));
  }
}
