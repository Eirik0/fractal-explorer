#![cfg_attr(not(test), warn(clippy::arithmetic_side_effects))]

use std::error::Error;
use std::fmt;
use std::num::NonZeroU32;

use fractal_core::{self, Palette, Point, Rgb, Size};
use fractal_engine::fractals::{Fractal, Julia};
use fractal_engine::render::{MAX_ITERATIONS, PassMask, RenderConfig, RenderStrategy};
use serde::{Deserialize, Serialize};

pub const MAX_IMAGE_DIMENSION: u32 = 16_384;
pub const MAX_IMAGE_PIXELS: u64 = 33_554_432;
pub const MAX_PALETTE_STOPS: usize = 256;
pub const MAX_COLOR_STEPS: u32 = 4_096;

pub const FRAME_HEADER_WORDS: usize = 6;
pub const CURSOR_WORDS: usize = 2;
pub const SPLIT_WORDS: usize = 4;
pub const COMPLETED_WORDS: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WireValidationError {
  InvalidSize { width: u32, height: u32 },
  PixelAreaExceeded { width: u32, height: u32, area: u64 },
  InvalidMaxIterations { max_iterations: u32 },
  InvalidPassMask { pass_mask: u16 },
  TooManyPaletteStops { count: usize },
  InvalidColorStepCount { steps: u32 },
  InvalidThreadCount { thread_count: u32 },
}

impl fmt::Display for WireValidationError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidSize { width, height } => {
        write!(f, "image size {width}x{height} outside 1..={MAX_IMAGE_DIMENSION}")
      }
      Self::PixelAreaExceeded { width, height, area } => {
        write!(f, "image size {width}x{height} ({area} px) exceeds {MAX_IMAGE_PIXELS} px cap")
      }
      Self::InvalidMaxIterations { max_iterations } => {
        write!(f, "maxIterations {max_iterations} outside 1..={MAX_ITERATIONS}")
      }
      Self::InvalidPassMask { pass_mask } => write!(f, "invalid passMask {pass_mask:#x}"),
      Self::TooManyPaletteStops { count } => {
        write!(f, "palette length {count} exceeds {MAX_PALETTE_STOPS}")
      }
      Self::InvalidColorStepCount { steps } => {
        write!(f, "color step count {steps} outside 1..={MAX_COLOR_STEPS}")
      }
      Self::InvalidThreadCount { thread_count } => {
        write!(f, "threadCount {thread_count} must be >= 1")
      }
    }
  }
}

impl Error for WireValidationError {}

#[derive(Debug)]
pub enum ClientMessageError {
  Json { source: serde_json::Error },
  Validation { source: WireValidationError },
}

impl fmt::Display for ClientMessageError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Json { source } => write!(f, "invalid JSON payload: {source}"),
      Self::Validation { source } => write!(f, "out-of-range message: {source}"),
    }
  }
}

impl Error for ClientMessageError {
  fn source(&self) -> Option<&(dyn Error + 'static)> {
    match self {
      Self::Json { source } => Some(source),
      Self::Validation { source } => Some(source),
    }
  }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClientCommand {
  Resize { size: Size<u32> },
  Pan { offset: Point<f64> },
  Zoom { center: Point<f64>, delta: f64 },
  FractalSettings { fractal: Fractal },
  RenderSettings { max_iterations: u32, strategy: RenderStrategy, passes: PassMask },
  ColorSettings { palette: Palette },
  ThreadSettings { thread_count: NonZeroU32 },
  ResetView,
}

/// Parses and validates a single client JSON message into a domain [`ClientCommand`].
///
/// # Errors
///
/// Returns [`ClientMessageError`] when JSON parsing fails or any field falls outside untrusted wire
/// bounds.
pub fn parse_client_command(raw: &str) -> Result<ClientCommand, ClientMessageError> {
  let message: ClientMessage =
    serde_json::from_str(raw).map_err(|source| ClientMessageError::Json { source })?;
  ClientCommand::try_from(message).map_err(|source| ClientMessageError::Validation { source })
}

const fn validate_render_settings(
  max_iterations: u32,
  pass_mask: u16,
) -> Result<PassMask, WireValidationError> {
  if max_iterations < 1 || max_iterations > MAX_ITERATIONS {
    return Err(WireValidationError::InvalidMaxIterations { max_iterations });
  }
  let Some(passes) = PassMask::try_new(pass_mask) else {
    return Err(WireValidationError::InvalidPassMask { pass_mask });
  };
  Ok(passes)
}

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
      FractalDescriptor::Julia { cx, cy } => Self::Julia { julia: Julia { c: Point::new(cx, cy) } },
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

impl TryFrom<ColorStep> for fractal_core::ColorStep {
  type Error = WireValidationError;

  fn try_from(value: ColorStep) -> Result<Self, Self::Error> {
    if !(1..=MAX_COLOR_STEPS).contains(&value.steps) {
      return Err(WireValidationError::InvalidColorStepCount { steps: value.steps });
    }
    Ok(Self { color: Rgb::new(value.r, value.g, value.b), steps: value.steps })
  }
}

impl From<fractal_core::ColorStep> for ColorStep {
  fn from(value: fractal_core::ColorStep) -> Self {
    Self { r: value.color.r, g: value.color.g, b: value.color.b, steps: value.steps }
  }
}

fn validate_palette(value: &[ColorStep]) -> Result<Palette, WireValidationError> {
  if value.len() > MAX_PALETTE_STOPS {
    return Err(WireValidationError::TooManyPaletteStops { count: value.len() });
  }
  let steps =
    value.iter().copied().map(fractal_core::ColorStep::try_from).collect::<Result<Vec<_>, _>>()?;
  Ok(Palette::new(&steps))
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(test, derive(Serialize))]
#[serde(tag = "type")]
enum ClientMessage {
  #[serde(rename = "0")]
  Resize { width: u32, height: u32 },
  #[serde(rename = "1")]
  Pan { dx: f64, dy: f64 },
  #[serde(rename = "2")]
  Zoom { x: f64, y: f64, delta: f64 },
  #[serde(rename = "3")]
  FractalSettings { fractal: FractalDescriptor },
  #[serde(rename = "4", rename_all = "camelCase")]
  RenderSettings { max_iterations: u32, strategy: RenderStrategyDescriptor, pass_mask: u16 },
  #[serde(rename = "5", rename_all = "camelCase")]
  ColorSettings { palette: Vec<ColorStep> },
  #[serde(rename = "6", rename_all = "camelCase")]
  ThreadSettings { thread_count: u32 },
  #[serde(rename = "7")]
  ResetView,
}

impl TryFrom<ClientMessage> for ClientCommand {
  type Error = WireValidationError;

  fn try_from(message: ClientMessage) -> Result<Self, Self::Error> {
    match message {
      ClientMessage::Resize { width, height } => {
        if !(1..=MAX_IMAGE_DIMENSION).contains(&width)
          || !(1..=MAX_IMAGE_DIMENSION).contains(&height)
        {
          return Err(WireValidationError::InvalidSize { width, height });
        }
        let size = Size::new(width, height);
        let area = size.area();
        if area > MAX_IMAGE_PIXELS {
          return Err(WireValidationError::PixelAreaExceeded { width, height, area });
        }
        Ok(Self::Resize { size })
      }
      ClientMessage::Pan { dx, dy } => Ok(Self::Pan { offset: Point::new(dx, dy) }),
      ClientMessage::Zoom { x, y, delta } => Ok(Self::Zoom { center: Point::new(x, y), delta }),
      ClientMessage::FractalSettings { fractal } => {
        Ok(Self::FractalSettings { fractal: fractal.into() })
      }
      ClientMessage::RenderSettings { max_iterations, strategy, pass_mask } => {
        let passes = validate_render_settings(max_iterations, pass_mask)?;
        Ok(Self::RenderSettings { max_iterations, strategy: strategy.into(), passes })
      }
      ClientMessage::ColorSettings { palette } => {
        Ok(Self::ColorSettings { palette: validate_palette(&palette)? })
      }
      ClientMessage::ThreadSettings { thread_count } => {
        let Some(thread_count) = NonZeroU32::new(thread_count) else {
          return Err(WireValidationError::InvalidThreadCount { thread_count });
        };
        Ok(Self::ThreadSettings { thread_count })
      }
      ClientMessage::ResetView => Ok(Self::ResetView),
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
#[serde(rename_all = "camelCase")]
pub struct ThreadConfig {
  pub max_threads: u32,
  pub thread_count: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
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
      threads: ThreadConfig {
        max_threads: config.max_threads().get(),
        thread_count: config.thread_count().get(),
      },
      fractal: config.fractal.into(),
      max_iterations: config.max_iterations,
      strategy: config.strategy.into(),
      pass_mask: config.passes.bits(),
      palette: config.palette.steps().iter().copied().map(Into::into).collect(),
    }
  }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<WireValidationError>();
  assert_send_sync::<ClientMessageError>();
  assert_send_sync::<ClientCommand>();
  assert_send_sync::<ServerMessage>();
};

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_golden_client_messages_round_trip() {
    let raw = include_str!("client-messages.golden.json");
    let expected_values: Vec<serde_json::Value> =
      serde_json::from_str(raw).expect("valid golden json array");
    let decoded: Vec<ClientMessage> =
      serde_json::from_str(raw).expect("all golden messages deserialize");

    assert_eq!(
      decoded,
      vec![
        ClientMessage::Resize { width: 1_920, height: 1_080 },
        ClientMessage::Pan { dx: 12.5, dy: -4.25 },
        ClientMessage::Zoom { x: 400.5, y: 300.25, delta: -120.5 },
        ClientMessage::FractalSettings { fractal: FractalDescriptor::Mandelbrot },
        ClientMessage::FractalSettings {
          fractal: FractalDescriptor::Julia { cx: -0.8, cy: 0.156 }
        },
        ClientMessage::RenderSettings {
          max_iterations: 50_000,
          strategy: RenderStrategyDescriptor::FloodFillDepthFirst,
          pass_mask: 1_045,
        },
        ClientMessage::ColorSettings {
          palette: vec![ColorStep { r: 0, g: 128, b: 255, steps: 256 }]
        },
        ClientMessage::ThreadSettings { thread_count: 16 },
        ClientMessage::ResetView,
      ]
    );

    let re_serialized: Vec<serde_json::Value> = decoded
      .iter()
      .map(|message| serde_json::to_value(message).expect("serialize client message"))
      .collect();
    assert_eq!(re_serialized, expected_values);
    for message in decoded {
      assert!(ClientCommand::try_from(message).is_ok());
    }

    // JavaScript omits trailing `.0` for integer-valued floats; verify serde coerces integer JSON
    // numbers into f64.
    let integer_float: ClientMessage =
      serde_json::from_str(r#"{"type":"3","fractal":{"fractal":"0","cx":-1,"cy":0.25}}"#)
        .expect("valid integer-float julia json");
    assert_eq!(
      integer_float,
      ClientMessage::FractalSettings { fractal: FractalDescriptor::Julia { cx: -1.0, cy: 0.25 } }
    );
  }

  #[test]
  fn test_golden_server_messages_round_trip() {
    let raw = include_str!("server-messages.golden.json");
    let expected_values: Vec<serde_json::Value> =
      serde_json::from_str(raw).expect("valid server golden json array");
    let decoded: Vec<ServerMessage> =
      serde_json::from_str(raw).expect("all golden server messages deserialize");

    assert_eq!(
      decoded,
      vec![
        ServerMessage::Init {
          threads: ThreadConfig { max_threads: 8, thread_count: 6 },
          fractal: FractalDescriptor::Mandelbrot,
          max_iterations: 100_000,
          strategy: RenderStrategyDescriptor::FloodFillBreadthFirst,
          pass_mask: 511,
          palette: vec![ColorStep { r: 0, g: 7, b: 100, steps: 32 }],
        },
        ServerMessage::Init {
          threads: ThreadConfig { max_threads: 4, thread_count: 2 },
          fractal: FractalDescriptor::Julia { cx: -0.8, cy: 0.156 },
          max_iterations: 25_000,
          strategy: RenderStrategyDescriptor::Scanline,
          pass_mask: 33,
          palette: vec![ColorStep { r: 12, g: 34, b: 56, steps: 128 }],
        },
      ]
    );

    let re_serialized: Vec<serde_json::Value> = decoded
      .iter()
      .map(|message| serde_json::to_value(message).expect("serialize server message"))
      .collect();
    assert_eq!(re_serialized, expected_values);
  }

  #[test]
  fn test_domain_conversions_and_serialize_server_init() {
    let julia_dto = FractalDescriptor::Julia { cx: -0.8, cy: 0.156 };
    let domain_fractal = Fractal::from(julia_dto);
    assert_eq!(FractalDescriptor::from(domain_fractal), julia_dto);
    assert_eq!(
      FractalDescriptor::from(Fractal::from(FractalDescriptor::Mandelbrot)),
      FractalDescriptor::Mandelbrot
    );

    for strategy_dto in [
      RenderStrategyDescriptor::Scanline,
      RenderStrategyDescriptor::FloodFillBreadthFirst,
      RenderStrategyDescriptor::FloodFillDepthFirst,
      RenderStrategyDescriptor::MarianiSilver,
    ] {
      assert_eq!(RenderStrategyDescriptor::from(RenderStrategy::from(strategy_dto)), strategy_dto);
    }

    let mut config = RenderConfig::new(NonZeroU32::new(8).expect("non-zero"));
    config.set_thread_count(NonZeroU32::new(4).expect("non-zero"));
    config.max_iterations = 25_000;
    config.palette = std::sync::Arc::new(
      validate_palette(&[ColorStep { r: 0, g: 7, b: 100, steps: 32 }]).expect("valid palette"),
    );

    let init = ServerMessage::from(config);
    let serialized = serde_json::to_string(&init).expect("valid server init json");
    assert_eq!(
      serialized,
      r#"{"type":"0","threads":{"maxThreads":8,"threadCount":4},"fractal":{"fractal":"1"},"maxIterations":25000,"strategy":"1","passMask":511,"palette":[{"r":0,"g":7,"b":100,"steps":32}]}"#
    );
  }

  #[test]
  fn test_resize_validation_bounds() {
    assert_eq!(
      ClientCommand::try_from(ClientMessage::Resize { width: 1, height: 1 }),
      Ok(ClientCommand::Resize { size: Size::new(1, 1) })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::Resize { width: 7_680, height: 4_320 }),
      Ok(ClientCommand::Resize { size: Size::new(7_680, 4_320) })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::Resize { width: MAX_IMAGE_DIMENSION, height: 2_048 }),
      Ok(ClientCommand::Resize { size: Size::new(MAX_IMAGE_DIMENSION, 2_048) })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::Resize { width: 0, height: 100 }),
      Err(WireValidationError::InvalidSize { width: 0, height: 100 })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::Resize { width: 100, height: 0 }),
      Err(WireValidationError::InvalidSize { width: 100, height: 0 })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::Resize { width: MAX_IMAGE_DIMENSION + 1, height: 1 }),
      Err(WireValidationError::InvalidSize { width: MAX_IMAGE_DIMENSION + 1, height: 1 })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::Resize { width: 1, height: MAX_IMAGE_DIMENSION + 1 }),
      Err(WireValidationError::InvalidSize { width: 1, height: MAX_IMAGE_DIMENSION + 1 })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::Resize { width: MAX_IMAGE_DIMENSION, height: 2_049 }),
      Err(WireValidationError::PixelAreaExceeded {
        width: MAX_IMAGE_DIMENSION,
        height: 2_049,
        area: u64::from(MAX_IMAGE_DIMENSION) * 2_049,
      })
    );
  }

  #[test]
  fn test_render_color_and_thread_validation_bounds() {
    assert!(
      ClientCommand::try_from(ClientMessage::RenderSettings {
        max_iterations: 1,
        strategy: RenderStrategyDescriptor::Scanline,
        pass_mask: 1,
      })
      .is_ok()
    );
    assert!(
      ClientCommand::try_from(ClientMessage::RenderSettings {
        max_iterations: MAX_ITERATIONS,
        strategy: RenderStrategyDescriptor::MarianiSilver,
        pass_mask: 0x0FFF,
      })
      .is_ok()
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::RenderSettings {
        max_iterations: 0,
        strategy: RenderStrategyDescriptor::Scanline,
        pass_mask: 1,
      }),
      Err(WireValidationError::InvalidMaxIterations { max_iterations: 0 })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::RenderSettings {
        max_iterations: MAX_ITERATIONS + 1,
        strategy: RenderStrategyDescriptor::Scanline,
        pass_mask: 1,
      }),
      Err(WireValidationError::InvalidMaxIterations { max_iterations: MAX_ITERATIONS + 1 })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::RenderSettings {
        max_iterations: 100,
        strategy: RenderStrategyDescriptor::Scanline,
        pass_mask: 0,
      }),
      Err(WireValidationError::InvalidPassMask { pass_mask: 0 })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::RenderSettings {
        max_iterations: 100,
        strategy: RenderStrategyDescriptor::Scanline,
        pass_mask: 0x1000,
      }),
      Err(WireValidationError::InvalidPassMask { pass_mask: 0x1000 })
    );

    assert!(ClientCommand::try_from(ClientMessage::ColorSettings { palette: Vec::new() }).is_ok());
    let max_palette =
      vec![ColorStep { r: 1, g: 2, b: 3, steps: MAX_COLOR_STEPS }; MAX_PALETTE_STOPS];
    assert!(ClientCommand::try_from(ClientMessage::ColorSettings { palette: max_palette }).is_ok());
    let oversized_palette = vec![ColorStep { r: 1, g: 2, b: 3, steps: 1 }; MAX_PALETTE_STOPS + 1];
    assert_eq!(
      ClientCommand::try_from(ClientMessage::ColorSettings { palette: oversized_palette }),
      Err(WireValidationError::TooManyPaletteStops { count: MAX_PALETTE_STOPS + 1 })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::ColorSettings {
        palette: vec![ColorStep { r: 0, g: 0, b: 0, steps: 0 }]
      }),
      Err(WireValidationError::InvalidColorStepCount { steps: 0 })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::ColorSettings {
        palette: vec![ColorStep { r: 0, g: 0, b: 0, steps: MAX_COLOR_STEPS + 1 }],
      }),
      Err(WireValidationError::InvalidColorStepCount { steps: MAX_COLOR_STEPS + 1 })
    );

    assert_eq!(
      ClientCommand::try_from(ClientMessage::ThreadSettings { thread_count: 1 }),
      Ok(ClientCommand::ThreadSettings { thread_count: NonZeroU32::MIN })
    );
    assert_eq!(
      ClientCommand::try_from(ClientMessage::ThreadSettings { thread_count: 0 }),
      Err(WireValidationError::InvalidThreadCount { thread_count: 0 })
    );
  }

  #[test]
  fn test_parse_client_command_rejects_malformed_json_and_out_of_range_payloads() {
    assert!(matches!(parse_client_command("{not json"), Err(ClientMessageError::Json { .. })));
    assert!(matches!(
      parse_client_command(r#"{"type":"0","width":0,"height":10}"#),
      Err(ClientMessageError::Validation {
        source: WireValidationError::InvalidSize { width: 0, height: 10 }
      })
    ));
    assert!(matches!(
      parse_client_command(r#"{"type":"4","maxIterations":100,"strategy":"0","passMask":0}"#),
      Err(ClientMessageError::Validation {
        source: WireValidationError::InvalidPassMask { pass_mask: 0 }
      })
    ));
    assert!(parse_client_command(r#"{"type":"7"}"#).is_ok());
  }
}
