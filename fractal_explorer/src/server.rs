mod api;
mod assets;
mod frame_encoder;

#[cfg(test)]
pub use api::RenderStrategyDescriptor;
pub use api::{ClientMessage, ServerMessage};
pub use assets::static_handler;
pub use frame_encoder::encode_frame;
