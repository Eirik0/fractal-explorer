use serde::{Deserialize, Serialize};

use crate::cartesian_space::Point;
use crate::fractals::{self, Fractal};
use crate::palette::{self, Palette, Rgb};
use crate::render::{RenderConfig, RenderStrategy};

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
pub enum RenderStrategyDescriptor {
  #[serde(rename = "0")]
  Scanline,
  #[serde(rename = "1")]
  FloodFillBreadthFirst,
  #[serde(rename = "2")]
  FloodFillDepthFirst,
  #[serde(rename = "3")]
  MarianiSilver,
}

impl From<RenderStrategyDescriptor> for RenderStrategy {
  fn from(value: RenderStrategyDescriptor) -> Self {
    match value {
      RenderStrategyDescriptor::Scanline => Self::Scanline,
      RenderStrategyDescriptor::FloodFillBreadthFirst => Self::FloodFillBreadthFirst,
      RenderStrategyDescriptor::FloodFillDepthFirst => Self::FloodFillDepthFirst,
      RenderStrategyDescriptor::MarianiSilver => Self::MarianiSilver,
    }
  }
}

impl From<RenderStrategy> for RenderStrategyDescriptor {
  fn from(value: RenderStrategy) -> Self {
    match value {
      RenderStrategy::Scanline => Self::Scanline,
      RenderStrategy::FloodFillBreadthFirst => Self::FloodFillBreadthFirst,
      RenderStrategy::FloodFillDepthFirst => Self::FloodFillDepthFirst,
      RenderStrategy::MarianiSilver => Self::MarianiSilver,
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

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(test, derive(Serialize))]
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
  RenderSettings { max_iterations: u32, strategy: RenderStrategyDescriptor, pass_mask: u16 },
  #[serde(rename = "5", rename_all = "camelCase")]
  ColorSettings { palette: Vec<ColorStep> },
  #[serde(rename = "6", rename_all = "camelCase")]
  ThreadSettings { thread_count: usize },
  #[serde(rename = "7")]
  ResetView,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadConfig {
  pub max_threads: usize,
  pub thread_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum ServerMessage {
  #[serde(rename = "0", rename_all = "camelCase")]
  Init {
    threads: ThreadConfig,
    fractal: FractalDescriptor,
    max_iterations: u32,
    strategy: RenderStrategyDescriptor,
    pass_mask: u16,
    palette: Vec<ColorStep>,
  },
}

impl From<RenderConfig> for ServerMessage {
  fn from(config: RenderConfig) -> Self {
    Self::Init {
      threads: ThreadConfig { max_threads: config.max_threads(), thread_count: config.thread_count() },
      fractal: config.fractal.into(),
      max_iterations: config.max_iterations,
      strategy: config.strategy.into(),
      pass_mask: config.passes.bits(),
      palette: config.palette.steps().iter().copied().map(Into::into).collect(),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_golden_client_messages_round_trip() {
    let raw = include_str!("client-messages.golden.json");
    let expected_values: Vec<serde_json::Value> = serde_json::from_str(raw).expect("valid golden json array");
    let decoded: Vec<ClientMessage> = serde_json::from_str(raw).expect("all golden messages deserialize");

    assert_eq!(
      decoded,
      vec![
        ClientMessage::Resize { width: 1_920, height: 1_080 },
        ClientMessage::Pan { dx: 12.5, dy: -4.25 },
        ClientMessage::Zoom { x: 400.5, y: 300.25, delta: -120.5 },
        ClientMessage::FractalSettings { fractal: FractalDescriptor::Mandelbrot },
        ClientMessage::FractalSettings { fractal: FractalDescriptor::Julia { cx: -0.8, cy: 0.156 } },
        ClientMessage::RenderSettings {
          max_iterations: 50_000,
          strategy: RenderStrategyDescriptor::FloodFillDepthFirst,
          pass_mask: 1_045,
        },
        ClientMessage::ColorSettings { palette: vec![ColorStep { r: 0, g: 128, b: 255, steps: 256 }] },
        ClientMessage::ThreadSettings { thread_count: 16 },
        ClientMessage::ResetView,
      ]
    );

    let re_serialized: Vec<serde_json::Value> =
      decoded.iter().map(|message| serde_json::to_value(message).expect("serialize client message")).collect();
    assert_eq!(re_serialized, expected_values);

    // JavaScript omits trailing `.0` for integer-valued floats; verify serde coerces integer JSON numbers into f64.
    let integer_float: ClientMessage =
      serde_json::from_str(r#"{"type":"3","fractal":"0","cx":-1,"cy":0.25}"#).expect("valid integer-float julia json");
    assert_eq!(integer_float, ClientMessage::FractalSettings { fractal: FractalDescriptor::Julia { cx: -1.0, cy: 0.25 } });
  }

  #[test]
  fn test_domain_conversions_and_serialize_server_init() {
    let julia_dto = FractalDescriptor::Julia { cx: -0.8, cy: 0.156 };
    let domain_fractal = Fractal::from(julia_dto);
    assert_eq!(FractalDescriptor::from(domain_fractal), julia_dto);
    assert_eq!(FractalDescriptor::from(Fractal::from(FractalDescriptor::Mandelbrot)), FractalDescriptor::Mandelbrot);

    for strategy_dto in [
      RenderStrategyDescriptor::Scanline,
      RenderStrategyDescriptor::FloodFillBreadthFirst,
      RenderStrategyDescriptor::FloodFillDepthFirst,
      RenderStrategyDescriptor::MarianiSilver,
    ] {
      assert_eq!(RenderStrategyDescriptor::from(RenderStrategy::from(strategy_dto)), strategy_dto);
    }

    let mut config = RenderConfig::new(8);
    config.set_thread_count(4);
    config.max_iterations = 25_000;
    config.palette = std::sync::Arc::new(Palette::from(vec![ColorStep { r: 0, g: 7, b: 100, steps: 32 }]));

    let init = ServerMessage::from(config);
    let serialized = serde_json::to_string(&init).expect("valid server init json");
    assert_eq!(
      serialized,
      r#"{"type":"0","threads":{"maxThreads":8,"threadCount":4},"fractal":{"fractal":"1"},"maxIterations":25000,"strategy":"1","passMask":511,"palette":[{"r":0,"g":7,"b":100,"steps":32}]}"#
    );
  }
}
