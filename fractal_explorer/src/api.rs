use serde::{Deserialize, Serialize};

use crate::cartesian_space::Point;
use crate::fractals::{self, Fractal};
use crate::palette::{self, Palette, Rgb};
use crate::render::RenderConfig;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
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

impl From<Fractal> for FractalDescriptor {
  fn from(value: Fractal) -> Self {
    match value {
      Fractal::Julia { julia } => Self::Julia { cx: julia.c.x, cy: julia.c.y },
      Fractal::Mandelbrot => Self::Mandelbrot,
    }
  }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ColorStep {
  pub r: u8,
  pub g: u8,
  pub b: u8,
  pub steps: u32,
}

impl From<ColorStep> for palette::ColorStep {
  fn from(value: ColorStep) -> Self {
    Self { color: Rgb::new(value.r, value.g, value.b), steps: value.steps }
  }
}

impl From<palette::ColorStep> for ColorStep {
  fn from(value: palette::ColorStep) -> Self {
    Self { r: value.color.r, g: value.color.g, b: value.color.b, steps: value.steps }
  }
}

impl From<Vec<ColorStep>> for Palette {
  fn from(value: Vec<ColorStep>) -> Self {
    let steps: Vec<palette::ColorStep> = value.into_iter().map(Into::into).collect();
    Self::new(&steps)
  }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type")]
pub enum ClientMessage {
  #[serde(rename = "0")]
  Resize { width: u32, height: u32 },
  #[serde(rename = "1")]
  Pan { dx: f64, dy: f64 },
  #[serde(rename = "2")]
  Zoom { x: f64, y: f64, delta: f64 },
  #[serde(rename = "3")]
  FractalSettings {
    #[serde(flatten)]
    fractal: FractalDescriptor,
  },
  #[serde(rename = "4", rename_all = "camelCase")]
  RenderSettings { max_iterations: u32 },
  #[serde(rename = "5", rename_all = "camelCase")]
  ColorSettings { palette: Vec<ColorStep> },
  #[serde(rename = "6", rename_all = "camelCase")]
  ThreadSettings { thread_count: usize },
  #[serde(rename = "7")]
  ResetView,
  #[serde(rename = "8", rename_all = "camelCase")]
  IndicatorSettings { render_indicator: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadConfig {
  pub max_threads: usize,
  pub thread_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInit {
  pub threads: ThreadConfig,
  pub fractal: FractalDescriptor,
  pub max_iterations: u32,
  pub palette: Vec<ColorStep>,
  pub render_indicator: bool,
}

impl From<RenderConfig> for ServerInit {
  fn from(config: RenderConfig) -> Self {
    Self {
      threads: ThreadConfig { max_threads: config.max_threads(), thread_count: config.thread_count() },
      fractal: config.fractal.into(),
      max_iterations: config.max_iterations,
      palette: config.palette.steps().iter().copied().map(Into::into).collect(),
      render_indicator: config.render_indicator,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_deserialize_settings_messages() {
    let mandelbrot: ClientMessage = serde_json::from_str(r#"{"type":"3","fractal":"1"}"#).expect("valid mandelbrot json");
    assert!(matches!(mandelbrot, ClientMessage::FractalSettings { fractal: FractalDescriptor::Mandelbrot }));

    let julia: ClientMessage =
      serde_json::from_str(r#"{"type":"3","fractal":"0","cx":-1,"cy":0.25}"#).expect("valid julia json");
    assert!(matches!(julia, ClientMessage::FractalSettings { fractal: FractalDescriptor::Julia { .. } }));

    let render: ClientMessage = serde_json::from_str(r#"{"type":"4","maxIterations":50000}"#).expect("valid render json");
    assert!(matches!(render, ClientMessage::RenderSettings { max_iterations: 50_000 }));

    let colors: ClientMessage =
      serde_json::from_str(r#"{"type":"5","palette":[{"r":0,"g":128,"b":255,"steps":256}]}"#).expect("valid color json");
    assert!(matches!(colors, ClientMessage::ColorSettings { ref palette } if palette.len() == 1 && palette[0].steps == 256));

    let threads: ClientMessage = serde_json::from_str(r#"{"type":"6","threadCount":16}"#).expect("valid thread json");
    assert!(matches!(threads, ClientMessage::ThreadSettings { thread_count: 16 }));

    let reset: ClientMessage = serde_json::from_str(r#"{"type":"7"}"#).expect("valid reset view json");
    assert!(matches!(reset, ClientMessage::ResetView));

    let indicator: ClientMessage =
      serde_json::from_str(r#"{"type":"8","renderIndicator":false}"#).expect("valid indicator json");
    assert!(matches!(indicator, ClientMessage::IndicatorSettings { render_indicator: false }));
  }

  #[test]
  fn test_serialize_server_init() {
    let init = ServerInit {
      threads: ThreadConfig { max_threads: 32, thread_count: 16 },
      fractal: FractalDescriptor::Mandelbrot,
      max_iterations: 100_000,
      palette: vec![ColorStep { r: 0, g: 7, b: 100, steps: 32 }],
      render_indicator: true,
    };
    let serialized = serde_json::to_string(&init).expect("valid server init json");
    assert_eq!(
      serialized,
      r#"{"threads":{"maxThreads":32,"threadCount":16},"fractal":{"fractal":"1"},"maxIterations":100000,"palette":[{"r":0,"g":7,"b":100,"steps":32}],"renderIndicator":true}"#
    );
  }
}
