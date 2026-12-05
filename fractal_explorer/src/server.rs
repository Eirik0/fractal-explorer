mod api;
mod assets;
mod auth;
mod browser;
mod cli;
mod frame_encoder;
mod idle;
mod instance;

pub use api::{ClientCommand, MAX_IMAGE_PIXELS, ServerMessage, parse_client_command};
pub use assets::static_handler;
pub use auth::{ServerAuth, apply_security_headers};
pub use browser::open_browser;
pub use cli::{CliAction, HELP_TEXT, ServerCliOptions, VERSION, parse_args};
pub use frame_encoder::encode_frame;
pub use idle::{IDLE_POLL_INTERVAL, IdleTracker};
pub use instance::{HealthResponse, InstanceAcquisition, acquire_instance};
