use std::cell::UnsafeCell;

use crate::cartesian_space::Rect;

// TODO add RGB

pub struct SafeImage {
  buffer: UnsafeCell<Vec<u32>>,
  width: u32,
  height: u32,
}

// Safety: We are manually managing concurrency. The user ensures disjoint writes.
#[allow(unsafe_code)]
unsafe impl Send for SafeImage {}
#[allow(unsafe_code)]
unsafe impl Sync for SafeImage {}

impl SafeImage {
  pub fn new(width: u32, height: u32) -> Self {
    let size = (width * height) as usize;
    Self { buffer: UnsafeCell::new(vec![0; size]), width, height }
  }

  #[allow(unsafe_code)]
  pub fn buffer(&self) -> &[u32] {
    // Safety: Safe to read if no threads are currently writing, or if tearing is acceptable.
    unsafe { &*self.buffer.get() }
  }

  #[allow(unsafe_code)]
  pub fn as_view(&self) -> SafeImageView {
    let start_ptr = unsafe { (*self.buffer.get()).as_mut_ptr() };
    let bounds = Rect { x: 0, y: 0, width: self.width, height: self.height };
    SafeImageView { start_ptr, stride: self.width, bounds }
  }
}

#[allow(unsafe_code)]
impl Clone for SafeImage {
  fn clone(&self) -> Self {
    let buffer = unsafe { &*self.buffer.get() };
    Self { width: self.width, height: self.height, buffer: UnsafeCell::new(buffer.clone()) }
  }
}

#[derive(Clone, Copy)]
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
  // TODO bounds function
  pub const fn x(&self) -> u32 {
    self.bounds.x
  }

  pub const fn y(&self) -> u32 {
    self.bounds.y
  }

  pub const fn width(&self) -> u32 {
    self.bounds.width
  }

  pub const fn height(&self) -> u32 {
    self.bounds.height
  }

  #[allow(clippy::inline_always, clippy::many_single_char_names)]
  #[inline(always)]
  #[allow(unsafe_code)]
  pub fn set(&self, x: u32, y: u32, r: u8, g: u8, b: u8) {
    let offset = (y * self.stride + x) as usize;
    let val = u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16) | (255 << 24);
    unsafe {
      *self.start_ptr.add(offset) = val;
    }
  }

  #[allow(unsafe_code)]
  pub const fn sub_image(&self, x: u32, y: u32, width: u32, height: u32) -> Self {
    let offset = (y * self.stride + x) as usize;
    Self {
      start_ptr: unsafe { self.start_ptr.add(offset) },
      stride: self.stride,
      bounds: Rect { x: self.bounds.x + x, y: self.bounds.y + y, width, height },
    }
  }

  pub const fn split(&self) -> (Self, Self) {
    if self.bounds.width > self.bounds.height { self.split_vertically() } else { self.split_horizontally() }
  }

  const fn split_horizontally(&self) -> (Self, Self) {
    let h1 = self.bounds.height.div_ceil(2);
    let h2 = self.bounds.height - h1;
    (self.sub_image(0, 0, self.bounds.width, h1), self.sub_image(0, h1, self.bounds.width, h2))
  }

  const fn split_vertically(&self) -> (Self, Self) {
    let w1 = self.bounds.width.div_ceil(2);
    let w2 = self.bounds.width - w1;
    (self.sub_image(0, 0, w1, self.bounds.height), self.sub_image(w1, 0, w2, self.bounds.height))
  }
}
