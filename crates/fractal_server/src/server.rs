mod assets;
mod auth;
mod browser;
mod cli;
mod frame_encoder;
mod idle;
mod instance;
mod session;

pub(crate) use self::assets::static_handler;
pub(crate) use self::auth::{ServerAuth, apply_security_headers};
pub(crate) use self::browser::open_browser;
pub(crate) use self::cli::{CliAction, HELP_TEXT, ServerCliOptions, VERSION, parse_args};
pub(crate) use self::frame_encoder::encode_frame;
pub(crate) use self::idle::IDLE_POLL_INTERVAL;
pub(crate) use self::instance::{HealthResponse, InstanceAcquisition, acquire_instance};
pub(crate) use self::session::{AppState, FramePoll};
