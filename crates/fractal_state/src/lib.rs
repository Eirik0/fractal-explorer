//! Pure `serde` wire DTOs, binary frame codecs ([`frame_codec`]), and fallible boundary validation
//! ([`wire`]).

#![forbid(unsafe_code)]
#![warn(clippy::print_stdout, clippy::print_stderr)]

pub mod frame_codec;
pub mod wire;
