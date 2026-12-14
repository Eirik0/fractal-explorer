mod assets;
mod auth;
mod browser;
mod cli;
mod frame_encoder;
mod idle;
mod instance;
mod session;

pub use self::assets::static_handler;
pub use self::auth::{ServerAuth, apply_security_headers};
pub use self::browser::open_browser;
pub use self::cli::{CliAction, HELP_TEXT, ServerCliOptions, VERSION, parse_args};
pub use self::frame_encoder::encode_frame;
pub use self::idle::IDLE_POLL_INTERVAL;
pub use self::instance::{HealthResponse, InstanceAcquisition, acquire_instance};
pub use self::session::{AppState, FramePoll};
