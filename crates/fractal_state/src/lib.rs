#![forbid(unsafe_code)]

mod wire;

pub use wire::{
  ClientCommand,
  ClientMessageError,
  ColorStep,
  FractalDescriptor,
  MAX_IMAGE_PIXELS,
  RenderStrategyDescriptor,
  ServerMessage,
  ThreadConfig,
  WireValidationError,
  parse_client_command,
};
