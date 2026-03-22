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
#[serde(tag = "fractal", rename_all = "camelCase")]
pub enum FractalDescriptor {
  Julia { cx: f64, cy: f64 },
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
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ClientMessage {
  Resize {
    width: u32,
    height: u32,
  },
  Pan {
    dx: f64,
    dy: f64,
  },
  Zoom {
    x: f64,
    y: f64,
    delta: f64,
  },
  #[serde(rename_all = "camelCase")]
  Settings {
    max_iterations: u32,
    #[serde(flatten)]
    fractal: FractalDescriptor,
  },
}
