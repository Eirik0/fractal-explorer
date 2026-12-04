mod api;
mod assets;
mod frame_encoder;

pub use api::{ClientCommand, MAX_IMAGE_PIXELS, ServerMessage, parse_client_command};
pub use assets::static_handler;
pub use frame_encoder::encode_frame;
