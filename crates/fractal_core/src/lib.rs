//! Zero-dependency geometry ([`CartesianSpace`]), [`Palette`] color LUTs, lock-free [`SafeImage`]
//! buffers, and atomic [`TaskControl`] cancellation primitives.

#![forbid(unsafe_code)]
#![warn(clippy::print_stdout, clippy::print_stderr)]

mod cartesian_space;
mod geometry;
mod palette;
mod safe_image;
mod task_control;

pub use self::cartesian_space::{
  CartesianSpace,
  MAX_TRANSFORM_LOG_SCALE,
  MAX_ZOOM_STEP,
  MAX_ZOOM_STEPS,
  MIN_PIXEL_ULP_MULTIPLIER,
  ROTATED_MIN_PIXEL_ULP_MULTIPLIER,
  RotatedRow,
  ViewTransform,
  ViewportPose,
  ViewportView,
};
pub use self::geometry::{Point, Rect, Size};
pub use self::palette::{ColorStep, Palette, Rgb};
pub use self::safe_image::{DIRTY_TILE_SIZE, DirtyTile, DirtyTileBatch, SafeImage, SafeImageView};
pub use self::task_control::{Interrupt, SplitEligibility, TaskControl};
