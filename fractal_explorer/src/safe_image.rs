use std::cell::UnsafeCell;

use crate::cartesian_space::{Point, Rect, Size};

/// A simple RGB color.
#[derive(Clone, Copy, Debug)]
pub struct Rgb {
  pub r: u8,
  pub g: u8,
  pub b: u8,
}

impl Rgb {
  pub fn to_u32(self) -> u32 {
    u32::from(self.r) | (u32::from(self.g) << 8) | (u32::from(self.b) << 16) | (255 << 24)
  }
}

/// An image buffer that allows concurrent writes to disjoint regions.
///
/// This struct wraps a `Vec<u32>` in an `UnsafeCell` to allow interior mutability. This enables writing to the buffer through
/// a shared reference without the performance cost of `Mutex` locking or atomic operations.
///
/// # Safety
///
/// Despite the name (which is intended to be ironic), this struct is not strictly thread-safe. Safety is achieved only by
/// ensuring that writers (via `SafeImageView`) operate on disjoint regions within the buffer. Concurrent reads are safe only
/// if there are no active writers to the buffer; or, if reading partially written data (tearing) is acceptable.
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

  /// Creates a view of the entire image.
  ///
  /// The returned `SafeImageView` can be split into smaller views for parallel processing.
  #[allow(unsafe_code)]
  pub fn as_view(&self) -> SafeImageView {
    let start_ptr = unsafe { (*self.buffer.get()).as_mut_ptr() };
    let bounds = Rect { origin: Point { x: 0, y: 0 }, size: self.size };
    SafeImageView { start_ptr, stride: self.size.width, bounds }
  }
}

#[allow(unsafe_code)]
impl Clone for SafeImage {
  /// Creates a deep copy of the image.
  ///
  /// This allocates a new buffer and copies all pixel data.
  fn clone(&self) -> Self {
    let buffer = unsafe { &*self.buffer.get() };
    Self { size: self.size, buffer: UnsafeCell::new(buffer.clone()) }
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
  /// Returns the bounds of this view relative to the original image.
  pub const fn bounds(&self) -> Rect<u32> {
    self.bounds
  }

  /// Sets the color of a pixel within this view.
  ///
  /// # Arguments
  ///
  /// * `coordinate` - The coordinate of the pixel being set, measured relative to the view's origin.
  /// * `color` - The RGB color to set.
  ///
  /// # Warning
  ///
  /// This method performs no bounds checking. Providing coordinates outside the view's bounds will result in undefined
  /// behavior. This includes overwriting memory owned by other views or writing to unallocated memory, causing crashes or heap
  /// corruption.
  #[allow(clippy::inline_always)]
  #[inline(always)]
  #[allow(unsafe_code)]
  pub fn set_color(&self, coordinate: Point<u32>, color: Rgb) {
    let offset = (coordinate.y * self.stride + coordinate.x) as usize;
    let val = color.to_u32();
    unsafe {
      *self.start_ptr.add(offset) = val;
    }
  }

  /// Splits the view into two halves.
  ///
  /// The split direction is determined by the aspect ratio: if the width is greater than the height, it splits vertically;
  /// otherwise, it splits horizontally.
  pub const fn split(&self) -> (Self, Self) {
    // TODO: handle the case where the image is too small to split (1x1)
    if self.bounds.size.width > self.bounds.size.height { self.split_vertically() } else { self.split_horizontally() }
  }

  const fn split_horizontally(&self) -> (Self, Self) {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let h1 = height.div_ceil(2);
    let h2 = height - h1;
    let left = self.sub_image(Rect { origin: Point { x: 0, y: 0 }, size: Size { width, height: h1 } });
    let right = self.sub_image(Rect { origin: Point { x: 0, y: h1 }, size: Size { width, height: h2 } });
    (left, right)
  }

  const fn split_vertically(&self) -> (Self, Self) {
    let Rect { origin: _, size: Size { width, height } } = self.bounds;
    let w1 = width.div_ceil(2);
    let w2 = width - w1;
    let top = self.sub_image(Rect { origin: Point { x: 0, y: 0 }, size: Size { width: w1, height } });
    let bottom = self.sub_image(Rect { origin: Point { x: w1, y: 0 }, size: Size { width: w2, height } });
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
      bounds: Rect {
        origin: Point { x: self.bounds.origin.x + rect.origin.x, y: self.bounds.origin.y + rect.origin.y },
        size: rect.size,
      },
    }
  }
}
