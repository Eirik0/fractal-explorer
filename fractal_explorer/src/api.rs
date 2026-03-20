use serde::Deserialize;

use crate::cartesian_space::Size;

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
  },
}
