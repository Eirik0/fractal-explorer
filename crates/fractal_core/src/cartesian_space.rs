use crate::geometry::{Point, Rect, Size};

/// Maximum single-command exponential zoom magnitude (`[-10.0, 10.0]`), matching
/// `MAX_ZOOM_STEPS * MAX_ZOOM_STEP` in [`CartesianSpace::transform_view`].
pub const MAX_TRANSFORM_LOG_SCALE: f64 = 10.0;
/// Maximum per-iteration exponential zoom magnitude inside [`CartesianSpace::transform_view`].
pub const MAX_ZOOM_STEP: f64 = 0.5;
/// Maximum number of per-command zoom sub-steps inside [`CartesianSpace::transform_view`].
pub const MAX_ZOOM_STEPS: usize = 20;
/// Minimum unrotated per-pixel step as a multiple of `f64::EPSILON`, keeping adjacent pixels
/// distinct across IEEE-754 exponent boundaries.
///
/// `proof-ref: math_01#per-pixel-mantissa-ulp-floor-and-subnormal-guard`
pub const MIN_PIXEL_ULP_MULTIPLIER: f64 = 4.0;
/// Minimum rotated dominant-axis per-pixel step as a multiple of `f64::EPSILON`.
pub const ROTATED_MIN_PIXEL_ULP_MULTIPLIER: f64 = 8.0;

const MIN_ZOOM_STEP: f64 = -MAX_ZOOM_STEP;
const MIN_PIXEL_RELATIVE_STEP: f64 = f64::EPSILON * MIN_PIXEL_ULP_MULTIPLIER;
const ROTATED_MIN_PIXEL_RELATIVE_STEP: f64 = f64::EPSILON * ROTATED_MIN_PIXEL_ULP_MULTIPLIER;

/// Resolution- and DPR-invariant camera framing (`span = scale_inv * sqrt(width * height)`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportView {
  pub center: Point<f64>,
  pub span: f64,
  pub rotation: f64,
}

impl ViewportView {
  #[must_use]
  pub const fn new(center: Point<f64>, span: f64, rotation: f64) -> Self {
    Self { center, span, rotation }
  }
}

/// Authoritative complex-plane viewport center, pixel scale, and orientation angle `(-PI, PI]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportPose {
  pub center: Point<f64>,
  pub scale_inv: f64,
  pub rotation: f64,
}

impl ViewportPose {
  #[must_use]
  pub const fn new(center: Point<f64>, scale_inv: f64, rotation: f64) -> Self {
    Self { center, scale_inv, rotation }
  }
}

/// Atomic screen-space 2D similarity camera delta applied in `(offset -> zoom -> rotate)` order:
/// 1. pan by `offset` backing pixels (`translate(-offset)`),
/// 2. zoom exponentially around `anchor` by `log_scale`,
/// 3. rotate camera orientation around `anchor` by `delta_rotation` radians.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewTransform {
  pub offset: Point<f64>,
  pub anchor: Point<f64>,
  pub log_scale: f64,
  pub delta_rotation: f64,
}

/// Opaque row-hoisted affine projector for evaluating complex coordinates along a single
/// horizontal scanline of a rotated [`CartesianSpace`] using plain `*` and `+` (`0` software
/// `fma`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotatedRow {
  origin: Point<f64>,
  step_cos: f64,
  step_sin: f64,
}

impl RotatedRow {
  #[must_use]
  #[inline]
  pub const fn transform_x(self, image_x: f64) -> Point<f64> {
    Point::new(self.origin.x + image_x * self.step_cos, self.origin.y + image_x * self.step_sin)
  }
}

/// Maps pixel coordinates (`+y` downward) to the mathematical complex plane (`+Im` upward).
///
/// Caches rotated top-left `origin` and per-pixel basis components `(step_cos, step_sin)` once per
/// command so unrotated (`rotation == 0.0`) rows stay on the 1D row-hoisted `cy` fast path while
/// rotated views evaluate global pixel coordinates with plain `*` and `+` (`0` software `fma`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CartesianSpace {
  image_size: Size<u32>,
  origin: Point<f64>,
  scale_inv: f64,
  rotation: f64,
  step_cos: f64,
  step_sin: f64,
}

impl CartesianSpace {
  /// Creates a new upright `CartesianSpace`, expanding `bounds` to match `image_size`.
  #[must_use]
  pub fn new(image_size: Size<u32>, bounds: Rect<f64>) -> Self {
    assert!(image_size.width > 0, "image dimensions must be non-zero (width == 0)");
    assert!(image_size.height > 0, "image dimensions must be non-zero (height == 0)");
    Self::from_bounds(image_size, bounds)
  }

  /// Creates a new `CartesianSpace` from a resolution- and DPR-invariant [`ViewportView`] where
  /// `view.span = scale_inv * sqrt(width * height)`.
  #[must_use]
  pub fn from_view(image_size: Size<u32>, view: ViewportView) -> Self {
    assert!(image_size.width > 0, "image dimensions must be non-zero (width == 0)");
    assert!(image_size.height > 0, "image dimensions must be non-zero (height == 0)");
    Self::try_from_view(image_size, view)
      .expect("cartesian view must be finite, positive span, and representable")
  }

  /// Sets the viewport to an explicit resolution- and DPR-invariant [`ViewportView`] where
  /// `view.span = scale_inv * sqrt(width * height)`.
  ///
  /// Ignores non-finite or non-positive inputs and unrepresentable centers
  /// (`max_scale < min_scale`), clamping out-of-envelope `scale_inv` into `[min_scale, max_scale]`
  /// so saved poses preserve `(center, rotation)` across DPR and window-size differences.
  pub fn set_view(&mut self, view: ViewportView) {
    if let Some(next) = Self::try_from_view(self.image_size, view) {
      *self = next;
    }
  }

  /// Updates the target image dimensions while preserving the complex viewport center, area,
  /// rotation, and square pixels.
  pub fn set_image_size(&mut self, image_size: Size<u32>) {
    assert!(image_size.width > 0, "image dimensions must be non-zero (width == 0)");
    assert!(image_size.height > 0, "image dimensions must be non-zero (height == 0)");
    if self.image_size == image_size {
      return;
    }
    let center = self.center();
    let old_pixels = f64::from(self.image_size.width) * f64::from(self.image_size.height);
    let new_pixels = f64::from(image_size.width) * f64::from(image_size.height);
    let target_scale = self.scale_inv * (old_pixels / new_pixels).sqrt();

    let candidate =
      Self::from_center_scale_and_rotation(image_size, center, target_scale, self.rotation);
    if candidate.is_valid() {
      *self = candidate;
      return;
    }

    let (min_scale, max_scale) = Self::scale_envelope(image_size, center, self.rotation);
    let (fallback_center, clamped_scale) = if max_scale < min_scale {
      let max_dimension = f64::from(image_size.width.max(image_size.height));
      let max_allowed = f64::MAX - max_dimension * min_scale;
      (
        Point::new(
          center.x.clamp(-max_allowed, max_allowed),
          center.y.clamp(-max_allowed, max_allowed),
        ),
        min_scale,
      )
    } else {
      (center, target_scale.clamp(min_scale, max_scale))
    };
    let fallback = Self::from_center_scale_and_rotation(
      image_size,
      fallback_center,
      clamped_scale,
      self.rotation,
    );
    assert!(fallback.is_valid(), "clamped resize must produce valid f64 precision");
    *self = fallback;
  }

  /// Applies an atomic screen-space similarity transform (`pan -> zoom -> rotate`).
  pub fn transform_view(&mut self, transform: ViewTransform) {
    if transform.offset.x != 0.0 || transform.offset.y != 0.0 {
      self.translate(Point::new(-transform.offset.x, -transform.offset.y));
    }
    if transform.log_scale != 0.0 {
      self.zoom(transform.anchor, transform.log_scale);
    }
    if transform.delta_rotation != 0.0 {
      self.rotate(transform.anchor, transform.delta_rotation);
    }
  }

  #[must_use]
  #[inline]
  pub const fn pose(&self) -> ViewportPose {
    ViewportPose::new(self.center(), self.scale_inv, self.rotation)
  }

  #[must_use]
  #[inline]
  pub const fn is_rotated(&self) -> bool {
    self.rotation != 0.0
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

  /// Hoists the row-constant `image_y` terms for sampling along a rotated scanline.
  #[must_use]
  #[inline]
  pub const fn rotated_row(&self, image_y: f64) -> RotatedRow {
    RotatedRow {
      origin: Point::new(
        self.origin.x + image_y * self.step_sin,
        self.origin.y - image_y * self.step_cos,
      ),
      step_cos: self.step_cos,
      step_sin: self.step_sin,
    }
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

  fn try_from_view(image_size: Size<u32>, view: ViewportView) -> Option<Self> {
    if !view.center.x.is_finite()
      || !view.center.y.is_finite()
      || !view.span.is_finite()
      || view.span <= 0.0
      || !view.rotation.is_finite()
    {
      return None;
    }
    let area_pixels = f64::from(image_size.width) * f64::from(image_size.height);
    let target_scale = view.span / area_pixels.sqrt();
    let normalized_rotation = normalize_rotation(view.rotation);
    let candidate = Self::from_center_scale_and_rotation(
      image_size,
      view.center,
      target_scale,
      normalized_rotation,
    );
    if candidate.is_valid() {
      return Some(candidate);
    }
    let (min_scale, max_scale) = Self::scale_envelope(image_size, view.center, normalized_rotation);
    if max_scale < min_scale {
      return None;
    }
    let clamped = Self::from_center_scale_and_rotation(
      image_size,
      view.center,
      target_scale.clamp(min_scale, max_scale),
      normalized_rotation,
    );
    assert!(clamped.is_valid(), "clamped set_view must produce valid f64 precision");
    Some(clamped)
  }

  fn from_center_and_scale(image_size: Size<u32>, center: Point<f64>, scale_inv: f64) -> Self {
    Self::from_center_scale_and_rotation(image_size, center, scale_inv, 0.0)
  }

  fn from_center_scale_and_rotation(
    image_size: Size<u32>,
    center: Point<f64>,
    scale_inv: f64,
    rotation: f64,
  ) -> Self {
    let half_w = 0.5 * f64::from(image_size.width);
    let half_h = 0.5 * f64::from(image_size.height);
    if rotation == 0.0 {
      return Self {
        image_size,
        origin: Point::new(center.x - half_w * scale_inv, center.y + half_h * scale_inv),
        scale_inv,
        rotation: 0.0,
        step_cos: scale_inv,
        step_sin: 0.0,
      };
    }
    let (cos_rotation, sin_rotation) = trig_for_rotation(rotation);
    let step_cos = scale_inv * cos_rotation;
    let step_sin = scale_inv * sin_rotation;
    let origin = Point::new(
      center.x - (half_w * step_cos + half_h * step_sin),
      center.y - (half_w * step_sin - half_h * step_cos),
    );
    Self { image_size, origin, scale_inv, rotation, step_cos, step_sin }
  }

  fn scale_envelope(image_size: Size<u32>, center: Point<f64>, rotation: f64) -> (f64, f64) {
    let relative_step =
      if rotation == 0.0 { MIN_PIXEL_RELATIVE_STEP } else { ROTATED_MIN_PIXEL_RELATIVE_STEP };
    let (cos_rotation, sin_rotation) = trig_for_rotation(rotation);
    let dominant_trig = cos_rotation.abs().max(sin_rotation.abs());
    let max_center = center.x.abs().max(center.y.abs());
    let max_dimension = f64::from(image_size.width.max(image_size.height));
    let min_normal = (f64::MIN_POSITIVE / dominant_trig).next_up();
    let min_scale = ((max_center * relative_step)
      / (dominant_trig - max_dimension * relative_step))
      .max(min_normal);
    let max_scale = ((f64::MAX - max_center) * 0.5) / max_dimension;
    (min_scale, max_scale)
  }

  fn translate(&mut self, offset: Point<f64>) {
    let candidate = Self {
      image_size: self.image_size,
      origin: self.transform_point(offset),
      scale_inv: self.scale_inv,
      rotation: self.rotation,
      step_cos: self.step_cos,
      step_sin: self.step_sin,
    };
    if candidate.is_valid() {
      *self = candidate;
    }
  }

  /// Zooms centered on a specific pixel coordinate.
  ///
  /// Uses exponential scaling (`new_scale = old_scale * (-zoom_factor).exp()`), clamping each call
  /// to `[-10.0, 10.0]` (`20` exact-difference `[-0.5, 0.5]` steps) while stopping cleanly at the
  /// `f64` per-pixel precision floor or finite overflow ceiling.
  ///
  /// `proof-ref: math_01#exponential-zoom-anchor-invariance`
  fn zoom(&mut self, center: Point<f64>, zoom_factor: f64) {
    if !zoom_factor.is_finite() {
      return;
    }
    let (cos_rotation, sin_rotation) = trig_for_rotation(self.rotation);
    let mut remaining = zoom_factor;
    for _ in 0..MAX_ZOOM_STEPS {
      if remaining == 0.0 {
        break;
      }
      let step = remaining.clamp(MIN_ZOOM_STEP, MAX_ZOOM_STEP);
      if !self.apply_zoom_step(center, step, cos_rotation, sin_rotation) {
        break;
      }
      remaining -= step;
    }
  }

  fn apply_zoom_step(
    &mut self,
    center: Point<f64>,
    step: f64,
    cos_rotation: f64,
    sin_rotation: f64,
  ) -> bool {
    let scale_inv = self.scale_inv * (-step).exp();
    let scale_delta = self.scale_inv - scale_inv;
    let origin = if self.is_rotated() {
      let rotated_x = center.x * cos_rotation + center.y * sin_rotation;
      let rotated_y = center.x * sin_rotation - center.y * cos_rotation;
      Point::new(self.origin.x + rotated_x * scale_delta, self.origin.y + rotated_y * scale_delta)
    } else {
      Point::new(self.origin.x + center.x * scale_delta, self.origin.y - center.y * scale_delta)
    };
    let candidate = Self {
      image_size: self.image_size,
      origin,
      scale_inv,
      rotation: self.rotation,
      step_cos: if self.is_rotated() { scale_inv * cos_rotation } else { scale_inv },
      step_sin: if self.is_rotated() { scale_inv * sin_rotation } else { 0.0 },
    };
    if !candidate.is_valid() {
      return false;
    }
    *self = candidate;
    true
  }

  /// Rotates the camera orientation in the complex plane around screen pixel `anchor` by
  /// `delta_rotation` radians (`> 0` twists the rendered image clockwise on screen).
  fn rotate(&mut self, anchor: Point<f64>, delta_rotation: f64) {
    let anchor_complex = self.transform_point(anchor);
    let rotation = normalize_rotation(self.rotation + delta_rotation);
    let (cos_rotation, sin_rotation) = trig_for_rotation(rotation);
    let step_cos = self.scale_inv * cos_rotation;
    let step_sin = self.scale_inv * sin_rotation;
    let origin = Point::new(
      anchor_complex.x - (anchor.x * step_cos + anchor.y * step_sin),
      anchor_complex.y - (anchor.x * step_sin - anchor.y * step_cos),
    );
    let candidate = Self {
      image_size: self.image_size,
      origin,
      scale_inv: self.scale_inv,
      rotation,
      step_cos,
      step_sin,
    };
    if candidate.is_valid() {
      *self = candidate;
    }
  }

  const fn center(&self) -> Point<f64> {
    self.transform_point(Point::new(
      (self.image_size.width as f64) * 0.5,
      (self.image_size.height as f64) * 0.5,
    ))
  }

  fn is_valid(&self) -> bool {
    if !self.scale_inv.is_finite()
      || self.scale_inv < f64::MIN_POSITIVE
      || !self.rotation.is_finite()
    {
      return false;
    }
    let width = f64::from(self.image_size.width);
    let height = f64::from(self.image_size.height);
    if !(self.scale_inv * (width * height).sqrt()).is_finite() {
      return false;
    }
    if !self.is_rotated() {
      let mut max_coord = 0.0_f64;
      for coord in [self.origin.x, self.origin.y, self.transform_x(width), self.transform_y(height)]
      {
        if !coord.is_finite() {
          return false;
        }
        max_coord = max_coord.max(coord.abs());
      }
      let min_scale = (max_coord * MIN_PIXEL_RELATIVE_STEP).max(f64::MIN_POSITIVE);
      return self.scale_inv >= min_scale;
    }

    let corners = [
      self.origin,
      self.transform_point(Point::new(width, 0.0)),
      self.transform_point(Point::new(0.0, height)),
      self.transform_point(Point::new(width, height)),
    ];
    let mut max_coord = 0.0_f64;
    for corner in corners {
      for coord in [corner.x, corner.y] {
        if !coord.is_finite() {
          return false;
        }
        max_coord = max_coord.max(coord.abs());
      }
    }
    let min_dominant_step = (max_coord * ROTATED_MIN_PIXEL_RELATIVE_STEP).max(f64::MIN_POSITIVE);
    self.step_cos.abs().max(self.step_sin.abs()) >= min_dominant_step
  }

  #[inline]
  const fn transform_point(&self, pixel: Point<f64>) -> Point<f64> {
    if !self.is_rotated() {
      return Point::new(self.transform_x(pixel.x), self.transform_y(pixel.y));
    }
    self.rotated_row(pixel.y).transform_x(pixel.x)
  }
}

/// Normalizes a finite angle in radians into `(-PI, PI]`, mapping `-0.0` and multiples of `TAU` to
/// exact `+0.0`.
fn normalize_rotation(radians: f64) -> f64 {
  let wrapped = radians.rem_euclid(std::f64::consts::TAU);
  let signed =
    if wrapped > std::f64::consts::PI { wrapped - std::f64::consts::TAU } else { wrapped };
  if signed == 0.0 { 0.0 } else { signed }
}

fn trig_for_rotation(rotation: f64) -> (f64, f64) {
  if rotation == 0.0 { (1.0, 0.0) } else { (rotation.cos(), rotation.sin()) }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<ViewportView>();
  assert_send_sync::<ViewportPose>();
  assert_send_sync::<ViewTransform>();
  assert_send_sync::<RotatedRow>();
  assert_send_sync::<CartesianSpace>();
  assert!(size_of::<CartesianSpace>() <= 64);
  assert!(MAX_ZOOM_STEPS == 20);
  assert!((MAX_TRANSFORM_LOG_SCALE - 20.0 * MAX_ZOOM_STEP).abs() <= 0.0);
  assert!((MAX_TRANSFORM_LOG_SCALE + 20.0 * MIN_ZOOM_STEP).abs() <= 0.0);
};

#[cfg(test)]
#[path = "cartesian_space_test.rs"]
mod tests;
