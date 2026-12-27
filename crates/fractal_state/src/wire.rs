#![cfg_attr(not(test), warn(clippy::arithmetic_side_effects))]

use std::error::Error;
use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;

use fractal_core::{self, Palette, Point, Rgb, Size, ViewTransform, ViewportView};
use fractal_engine::fractals::{Fractal, Julia};
use fractal_engine::render::{
  MAX_ITERATIONS,
  MIN_ITERATIONS,
  PassMask,
  RenderCommand,
  RenderConfig,
  RenderStrategy,
};
use serde::{Deserialize, Serialize};

use crate::presets::{PRESETS, Preset};

pub const MAX_IMAGE_DIMENSION: u32 = 16_384;
pub const MAX_IMAGE_PIXELS: u64 = 33_554_432;
pub const MAX_PALETTE_STOPS: usize = 256;
pub const MIN_COLOR_STEPS: u32 = 1;
pub const MAX_COLOR_STEPS: u32 = 4_096;
pub const WEBSOCKET_CLOSE_SUPERSEDED: u16 = 4_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WireValidationError {
  InvalidSize { width: u32, height: u32 },
  PixelAreaExceeded { width: u32, height: u32, area: u64 },
  InvalidViewSpan { span: f64 },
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
      Self::InvalidViewSpan { span } => {
        write!(f, "setView span {span} must be >= {:e}", f64::MIN_POSITIVE)
      }
      Self::InvalidMaxIterations { max_iterations } => {
        write!(f, "maxIterations {max_iterations} outside {MIN_ITERATIONS}..={MAX_ITERATIONS}")
      }
      Self::InvalidPassMask { pass_mask } => write!(f, "invalid passMask {pass_mask:#x}"),
      Self::TooManyPaletteStops { count } => {
        write!(f, "palette length {count} exceeds {MAX_PALETTE_STOPS}")
      }
      Self::InvalidColorStepCount { steps } => {
        write!(f, "color step count {steps} outside {MIN_COLOR_STEPS}..={MAX_COLOR_STEPS}")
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
  TransformView { transform: ViewTransform },
  SetView { view: ViewportView },
  FractalSettings { fractal: Fractal },
  RenderSettings { max_iterations: u32, strategy: RenderStrategy, passes: PassMask },
  ColorSettings { palette: Palette },
  ThreadSettings { thread_count: NonZeroU32 },
  ResetView,
}

impl ClientCommand {
  /// Applies any persistent configuration update in `self` to `config` and lowers the command into
  /// a [`RenderCommand`] for [`fractal_engine::render::RenderCoordinator`].
  #[must_use]
  pub fn into_render_command(self, config: &mut RenderConfig) -> RenderCommand {
    match self {
      Self::Resize { size } => RenderCommand::SetSize { size },
      Self::TransformView { transform } => RenderCommand::TransformView { transform },
      Self::SetView { view } => RenderCommand::SetView { view },
      Self::ResetView => RenderCommand::ResetView,
      Self::FractalSettings { fractal } => {
        config.fractal = fractal;
        RenderCommand::SetConfig { config: config.clone() }
      }
      Self::RenderSettings { max_iterations, strategy, passes } => {
        config.max_iterations = max_iterations;
        config.strategy = strategy;
        config.passes = passes;
        RenderCommand::SetConfig { config: config.clone() }
      }
      Self::ColorSettings { palette } => {
        config.palette = Arc::new(palette);
        RenderCommand::SetConfig { config: config.clone() }
      }
      Self::ThreadSettings { thread_count } => {
        config.set_thread_count(thread_count);
        RenderCommand::SetConfig { config: config.clone() }
      }
    }
  }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SequencedClientCommand {
  pub seq: u32,
  pub command: ClientCommand,
}

/// Parses and validates a single client JSON envelope into a [`SequencedClientCommand`].
///
/// # Errors
///
/// Returns [`ClientMessageError`] when JSON parsing fails or any field falls outside untrusted wire
/// bounds.
pub fn parse_client_command(raw: &str) -> Result<SequencedClientCommand, ClientMessageError> {
  let envelope: ClientEnvelope =
    serde_json::from_str(raw).map_err(|source| ClientMessageError::Json { source })?;
  SequencedClientCommand::try_from(envelope)
    .map_err(|source| ClientMessageError::Validation { source })
}

/// Serializes a [`ServerMessage`] into its compact UTF-8 wire JSON representation.
#[must_use]
pub fn encode_server_message(message: &ServerMessage) -> String {
  serde_json::to_string(message).expect("ServerMessage serialization is infallible")
}

const fn validate_render_settings(
  max_iterations: u32,
  pass_mask: u16,
) -> Result<PassMask, WireValidationError> {
  if max_iterations < MIN_ITERATIONS || max_iterations > MAX_ITERATIONS {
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
    if !(MIN_COLOR_STEPS..=MAX_COLOR_STEPS).contains(&value.steps) {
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

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(test, derive(Serialize))]
struct PanDelta {
  dx: f64,
  dy: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(test, derive(Serialize))]
#[serde(rename_all = "camelCase")]
struct AnchoredTransform {
  anchor_x: f64,
  anchor_y: f64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  log_scale: Option<f64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  delta_rotation: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(test, derive(Serialize))]
#[serde(tag = "type")]
enum ClientMessage {
  #[serde(rename = "0")]
  Resize { width: u32, height: u32 },
  #[serde(rename = "1")]
  TransformView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pan: Option<PanDelta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchored: Option<AnchoredTransform>,
  },
  #[serde(rename = "2", rename_all = "camelCase")]
  SetView { center_x: f64, center_y: f64, span: f64, rotation: f64 },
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

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(test, derive(Serialize))]
struct ClientEnvelope {
  seq: u32,
  command: ClientMessage,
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
      ClientMessage::TransformView { pan, anchored } => {
        let mut transform = ViewTransform::default();
        if let Some(delta) = pan {
          transform.offset = Point::new(delta.dx, delta.dy);
        }
        if let Some(anchored) = anchored {
          transform.anchor = Point::new(anchored.anchor_x, anchored.anchor_y);
          transform.log_scale = anchored.log_scale.unwrap_or(0.0);
          transform.delta_rotation = anchored.delta_rotation.unwrap_or(0.0);
        }
        Ok(Self::TransformView { transform })
      }
      ClientMessage::SetView { center_x, center_y, span, rotation } => {
        if span < f64::MIN_POSITIVE {
          return Err(WireValidationError::InvalidViewSpan { span });
        }
        Ok(Self::SetView {
          view: ViewportView::new(Point::new(center_x, center_y), span, rotation),
        })
      }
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

impl TryFrom<ClientEnvelope> for SequencedClientCommand {
  type Error = WireValidationError;

  fn try_from(envelope: ClientEnvelope) -> Result<Self, Self::Error> {
    Ok(Self { seq: envelope.seq, command: ClientCommand::try_from(envelope.command)? })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
#[serde(rename_all = "camelCase")]
pub struct ThreadConfig {
  pub max_threads: u32,
  pub thread_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
#[serde(rename_all = "camelCase")]
pub struct PresetView {
  pub center_x: f64,
  pub center_y: f64,
  pub span: f64,
  pub rotation: f64,
}

impl From<ViewportView> for PresetView {
  fn from(value: ViewportView) -> Self {
    Self {
      center_x: value.center.x,
      center_y: value.center.y,
      span: value.span,
      rotation: value.rotation,
    }
  }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
#[serde(rename_all = "camelCase")]
pub struct PresetDescriptor {
  pub id: String,
  pub name: String,
  pub subtitle: String,
  pub fractal: FractalDescriptor,
  pub view: PresetView,
}

impl From<&Preset> for PresetDescriptor {
  fn from(value: &Preset) -> Self {
    Self {
      id: value.id.to_owned(),
      name: value.name.to_owned(),
      subtitle: value.subtitle.to_owned(),
      fractal: value.fractal.into(),
      view: value.view.into(),
    }
  }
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
    presets: Vec<PresetDescriptor>,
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
      presets: PRESETS.iter().map(PresetDescriptor::from).collect(),
    }
  }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<WireValidationError>();
  assert_send_sync::<ClientMessageError>();
  assert_send_sync::<ClientCommand>();
  assert_send_sync::<SequencedClientCommand>();
  assert_send_sync::<PresetView>();
  assert_send_sync::<PresetDescriptor>();
  assert_send_sync::<ServerMessage>();
};

#[cfg(test)]
#[path = "wire_test.rs"]
mod tests;
