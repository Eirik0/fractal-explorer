const MIN_ZOOM_FACTOR: f64 = -0.5;
const MAX_ZOOM_FACTOR: f64 = 0.5;
const MAX_ZOOM_STEPS: usize = 8;
// Ensures adjacent pixels remain >= 2 ULPs apart across IEEE-754 exponent boundaries.
// proof-ref: math_01#per-pixel-mantissa-ulp-floor-and-subnormal-guard
const MIN_PIXEL_RELATIVE_STEP: f64 = f64::EPSILON * 4.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point<T> {
  pub x: T,
  pub y: T,
}

impl<T> Point<T> {
  #[must_use]
  pub const fn new(x: T, y: T) -> Self {
    Self { x, y }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size<T> {
  pub width: T,
  pub height: T,
}

impl<T> Size<T> {
  #[must_use]
  pub const fn new(width: T, height: T) -> Self {
    Self { width, height }
  }
}

impl Size<u32> {
  #[must_use]
  #[inline]
  pub fn area(self) -> u64 {
    u64::from(self.width) * u64::from(self.height)
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect<T> {
  pub origin: Point<T>,
  pub size: Size<T>,
}

impl<T> Rect<T> {
  #[must_use]
  pub const fn new(origin: Point<T>, size: Size<T>) -> Self {
    Self { origin, size }
  }
}

/// Authoritative top-left complex-plane origin (`+Im` upward) and complex-units-per-pixel scale of
/// a rendered frame, anchoring client-side gesture reprojection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportPose {
  pub origin: Point<f64>,
  pub scale_inv: f64,
}

impl ViewportPose {
  #[must_use]
  pub const fn new(origin: Point<f64>, scale_inv: f64) -> Self {
    Self { origin, scale_inv }
  }
}

/// Maps pixel coordinates (`+y` downward) to the mathematical complex plane (`+Im` upward).
///
/// Stores `origin` at the top-left corner `(left_re, top_im)` and keeps target pixel dimensions
/// private solely to preserve square-pixel aspect-ratio invariants (`SafeImage` is the sole public
/// authority on framebuffer dimensions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CartesianSpace {
  image_size: Size<u32>,
  origin: Point<f64>,
  scale_inv: f64,
}

impl CartesianSpace {
  /// Creates a new `CartesianSpace`, expanding `bounds` to match the aspect ratio of `image_size`.
  #[must_use]
  pub fn new(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    assert!(image_size.width > 0, "image dimensions must be non-zero (width == 0)");
    assert!(image_size.height > 0, "image dimensions must be non-zero (height == 0)");
    Self::from_bounds(image_size, bounds)
  }

  /// Resets the Cartesian viewport to `bounds`, expanding to match the current image aspect ratio.
  pub fn set_bounds(&mut self, bounds: Rect<f64>) {
    *self = Self::from_bounds(self.image_size, bounds);
  }

  /// Updates the target image dimensions while preserving the Cartesian viewport center, area, and
  /// square pixels.
  pub fn set_image_size(&mut self, image_size: Size<u32>) {
    assert!(image_size.width > 0, "image dimensions must be non-zero (width == 0)");
    assert!(image_size.height > 0, "image dimensions must be non-zero (height == 0)");
    if self.image_size == image_size {
      return;
    }
    let center = Point::new(
      self.transform_x(f64::from(self.image_size.width) * 0.5),
      self.transform_y(f64::from(self.image_size.height) * 0.5),
    );
    let old_pixels = f64::from(self.image_size.width) * f64::from(self.image_size.height);
    let new_pixels = f64::from(image_size.width) * f64::from(image_size.height);
    let target_scale = self.scale_inv * (old_pixels / new_pixels).sqrt();

    let candidate = Self::from_center_and_scale(image_size, center, target_scale);
    if candidate.is_valid() {
      *self = candidate;
      return;
    }

    let max_center = center.x.abs().max(center.y.abs());
    let max_dimension = f64::from(image_size.width.max(image_size.height));
    let min_scale = ((max_center * MIN_PIXEL_RELATIVE_STEP)
      / (1.0 - max_dimension * MIN_PIXEL_RELATIVE_STEP))
      .max(f64::MIN_POSITIVE);
    let max_scale = ((f64::MAX - max_center) * 0.5) / max_dimension;
    let (fallback_center, clamped_scale) = if max_scale < min_scale {
      let max_allowed = f64::MAX - max_dimension * min_scale;
      (
        Point::new(
          center.x.clamp(-max_allowed, max_allowed),
          center.y.clamp(-max_allowed, max_allowed),
        ),
        min_scale,
      )
    } else if target_scale < min_scale {
      (center, min_scale)
    } else {
      (center, max_scale)
    };
    let fallback = Self::from_center_and_scale(image_size, fallback_center, clamped_scale);
    assert!(fallback.is_valid(), "clamped resize must produce valid f64 precision");
    *self = fallback;
  }

  pub fn translate(&mut self, offset: Point<f64>) {
    let candidate = Self {
      image_size: self.image_size,
      origin: Point::new(self.transform_x(offset.x), self.transform_y(offset.y)),
      scale_inv: self.scale_inv,
    };
    if candidate.is_valid() {
      *self = candidate;
    }
  }

  /// Zooms centered on a specific pixel coordinate.
  ///
  /// Uses exponential scaling (`new_scale = old_scale * (-zoom_factor).exp()`), clamping each call
  /// to `[-4.0, 4.0]` and applying it in exact-difference `[-0.5, 0.5]` steps while stopping
  /// cleanly at the `f64` per-pixel precision floor or finite overflow ceiling.
  ///
  /// `proof-ref: math_01#exponential-zoom-anchor-invariance`
  pub fn zoom(&mut self, center: Point<f64>, zoom_factor: f64) {
    let mut remaining = zoom_factor;
    for _ in 0..MAX_ZOOM_STEPS {
      if remaining == 0.0 {
        break;
      }
      let step = remaining.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
      if !self.apply_zoom_step(center, step) {
        break;
      }
      remaining -= step;
    }
  }

  #[must_use]
  #[inline]
  pub const fn pose(&self) -> ViewportPose {
    ViewportPose::new(self.origin, self.scale_inv)
  }

  #[must_use]
  #[inline]
  pub const fn transform_x(&self, image_x: f64) -> f64 {
    image_x * self.scale_inv + self.origin.x
  }

  #[must_use]
  #[inline]
  pub const fn transform_y(&self, image_y: f64) -> f64 {
    self.origin.y - image_y * self.scale_inv
  }

  fn from_bounds(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    assert!(bounds.size.width.is_finite(), "cartesian bounds width must be finite");
    assert!(bounds.size.height.is_finite(), "cartesian bounds height must be finite");
    assert!(bounds.size.width > 0.0, "cartesian bounds width must be positive");
    assert!(bounds.size.height > 0.0, "cartesian bounds height must be positive");
    let center = Point::new(
      bounds.origin.x + bounds.size.width * 0.5,
      bounds.origin.y + bounds.size.height * 0.5,
    );
    let scale_inv = (bounds.size.width / f64::from(image_size.width))
      .max(bounds.size.height / f64::from(image_size.height));
    let space = Self::from_center_and_scale(image_size, center, scale_inv);
    assert!(space.is_valid(), "cartesian bounds must maintain valid f64 precision");
    space
  }

  fn from_center_and_scale(image_size: Size<u32>, center: Point<f64>, scale_inv: f64) -> Self {
    Self {
      image_size,
      origin: Point::new(
        center.x - 0.5 * f64::from(image_size.width) * scale_inv,
        center.y + 0.5 * f64::from(image_size.height) * scale_inv,
      ),
      scale_inv,
    }
  }

  fn apply_zoom_step(&mut self, center: Point<f64>, step: f64) -> bool {
    let scale_inv = self.scale_inv * (-step).exp();
    let scale_delta = self.scale_inv - scale_inv;
    let candidate = Self {
      image_size: self.image_size,
      origin: Point::new(
        self.origin.x + center.x * scale_delta,
        self.origin.y - center.y * scale_delta,
      ),
      scale_inv,
    };
    if !candidate.is_valid() {
      return false;
    }
    *self = candidate;
    true
  }

  fn is_valid(&self) -> bool {
    if !self.scale_inv.is_finite() || self.scale_inv < f64::MIN_POSITIVE {
      return false;
    }
    let end_x = self.transform_x(f64::from(self.image_size.width));
    let end_y = self.transform_y(f64::from(self.image_size.height));
    if !self.origin.x.is_finite()
      || !self.origin.y.is_finite()
      || !end_x.is_finite()
      || !end_y.is_finite()
    {
      return false;
    }
    let max_coord = self.origin.x.abs().max(end_x.abs()).max(self.origin.y.abs()).max(end_y.abs());
    let min_scale = (max_coord * MIN_PIXEL_RELATIVE_STEP).max(f64::MIN_POSITIVE);
    self.scale_inv >= min_scale && self.origin.x < end_x && self.origin.y > end_y
  }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<Point<f64>>();
  assert_send_sync::<Size<u32>>();
  assert_send_sync::<Rect<u32>>();
  assert_send_sync::<ViewportPose>();
  assert_send_sync::<CartesianSpace>();
};

#[cfg(test)]
#[path = "cartesian_space_test.rs"]
mod tests;
