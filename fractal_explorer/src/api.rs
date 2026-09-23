use serde::Deserialize;

use crate::cartesian_space::{Point, Size};
use crate::fractals::{self, Fractal};

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct ImageDimensions {
  pub width: u32,
  pub height: u32,
}

impl From<ImageDimensions> for Size<u32> {
  fn from(value: ImageDimensions) -> Self {
    Self { width: value.width, height: value.height }
  }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(tag = "fractal")]
pub enum FractalDescriptor {
  #[serde(rename = "0")]
  Julia { cx: f64, cy: f64 },
  #[serde(rename = "1")]
  Mandelbrot,
}

impl From<FractalDescriptor> for Fractal {
  fn from(value: FractalDescriptor) -> Self {
    match value {
      FractalDescriptor::Julia { cx, cy } => Self::Julia { julia: fractals::Julia { c: Point::new(cx, cy) } },
      FractalDescriptor::Mandelbrot => Self::Mandelbrot,
    }
  }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(tag = "type")]
pub enum ClientMessage {
  #[serde(rename = "0")]
  Resize { width: u32, height: u32 },
  #[serde(rename = "1")]
  Pan { dx: f64, dy: f64 },
  #[serde(rename = "2")]
  Zoom { x: f64, y: f64, delta: f64 },
  #[serde(rename = "3", rename_all = "camelCase")]
  Settings {
    #[serde(flatten)]
    fractal: FractalDescriptor,
    max_iterations: u32,
  },
}
