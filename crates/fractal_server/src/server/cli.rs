use std::error::Error;
use std::ffi::OsStr;
use std::fmt;

pub(crate) const VERSION: &str = match option_env!("FRACTAL_EXPLORER_VERSION") {
  Some(version) if !version.is_empty() => version,
  Some(_) | None => env!("CARGO_PKG_VERSION"),
};

pub(crate) const HELP_TEXT: &str = "\
Usage: fractal_explorer [OPTIONS]

Options:
      --port <PORT>  Bind strictly to 127.0.0.1:<PORT> instead of auto-selecting a free port
      --no-open      Do not open a browser, skip single-instance handoff, and disable idle exit
  -V, --version      Print version information and exit
  -h, --help         Print this help message and exit";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CliError {
  NonUtf8Argument,
  MissingPortValue,
  NonUtf8PortValue,
  DuplicatePort,
  InvalidPort { value: String },
  UnrecognizedArgument { arg: String },
}

impl fmt::Display for CliError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NonUtf8Argument => write!(f, "invalid non-UTF-8 command-line argument"),
      Self::MissingPortValue => {
        write!(f, "missing value for '--port' (expected a TCP port in 0..=65535)")
      }
      Self::NonUtf8PortValue => write!(f, "invalid non-UTF-8 value for '--port'"),
      Self::DuplicatePort => write!(f, "'--port' may only be specified once"),
      Self::InvalidPort { value } => {
        write!(f, "invalid port '{value}' (expected an integer in 0..=65535)")
      }
      Self::UnrecognizedArgument { arg } => {
        write!(f, "unrecognized argument '{arg}' (run with '--help' for usage)")
      }
    }
  }
}

impl Error for CliError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ServerCliOptions {
  pub(crate) port: Option<u16>,
  pub(crate) no_open: bool,
}

impl ServerCliOptions {
  #[must_use]
  pub(crate) const fn uses_single_instance(self) -> bool {
    !self.no_open && self.port.is_none()
  }

  #[must_use]
  pub(crate) const fn uses_idle_exit(self) -> bool {
    !self.no_open
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CliAction {
  PrintHelp,
  PrintVersion,
  Run { options: ServerCliOptions },
}

pub(crate) fn parse_args<I, S>(args: I) -> Result<CliAction, CliError>
where
  I: IntoIterator<Item = S>,
  S: AsRef<OsStr>,
{
  let mut iter = args.into_iter();
  let mut port = None;
  let mut no_open = false;

  while let Some(raw_arg) = iter.next() {
    let Some(arg) = raw_arg.as_ref().to_str() else {
      return Err(CliError::NonUtf8Argument);
    };
    match arg {
      "-h" | "--help" => return Ok(CliAction::PrintHelp),
      "-V" | "--version" => return Ok(CliAction::PrintVersion),
      "--no-open" => no_open = true,
      "--port" => {
        let Some(value_raw) = iter.next() else {
          return Err(CliError::MissingPortValue);
        };
        let Some(value) = value_raw.as_ref().to_str() else {
          return Err(CliError::NonUtf8PortValue);
        };
        port = Some(parse_port_value(value, port)?);
      }
      _ if let Some(value) = arg.strip_prefix("--port=") => {
        port = Some(parse_port_value(value, port)?);
      }
      _ => return Err(CliError::UnrecognizedArgument { arg: arg.to_owned() }),
    }
  }

  Ok(CliAction::Run { options: ServerCliOptions { port, no_open } })
}

fn parse_port_value(value: &str, existing: Option<u16>) -> Result<u16, CliError> {
  if existing.is_some() {
    return Err(CliError::DuplicatePort);
  }
  value.parse::<u16>().map_err(|_| CliError::InvalidPort { value: value.to_owned() })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_version_is_non_empty_semver() {
    let parts: Vec<&str> = VERSION.split('.').collect();
    assert_eq!(parts.len(), 3, "expected MAJOR.MINOR.PATCH version, got {VERSION}");
    for part in parts {
      assert!(part.parse::<u32>().is_ok(), "non-numeric semver component in {VERSION}");
    }
  }

  #[test]
  fn test_parse_args_defaults_and_flags() {
    assert_eq!(
      parse_args(std::iter::empty::<&str>()),
      Ok(CliAction::Run { options: ServerCliOptions { port: None, no_open: false } })
    );
    assert_eq!(
      parse_args(["--port", "3000", "--no-open"]),
      Ok(CliAction::Run { options: ServerCliOptions { port: Some(3000), no_open: true } })
    );
    assert_eq!(
      parse_args(["--port=8080"]),
      Ok(CliAction::Run { options: ServerCliOptions { port: Some(8080), no_open: false } })
    );
    assert_eq!(parse_args(["--version"]), Ok(CliAction::PrintVersion));
    assert_eq!(parse_args(["-V"]), Ok(CliAction::PrintVersion));
    assert_eq!(parse_args(["--help"]), Ok(CliAction::PrintHelp));
    assert_eq!(parse_args(["-h"]), Ok(CliAction::PrintHelp));
  }

  #[test]
  fn test_cli_option_mode_predicates() {
    let default_opts = ServerCliOptions { port: None, no_open: false };
    assert!(default_opts.uses_single_instance());
    assert!(default_opts.uses_idle_exit());

    let explicit_port = ServerCliOptions { port: Some(4000), no_open: false };
    assert!(!explicit_port.uses_single_instance());
    assert!(explicit_port.uses_idle_exit());

    let dev_supervised = ServerCliOptions { port: Some(3000), no_open: true };
    assert!(!dev_supervised.uses_single_instance());
    assert!(!dev_supervised.uses_idle_exit());
  }

  #[test]
  fn test_parse_args_rejects_invalid_and_duplicate_inputs() {
    assert_eq!(parse_args(["--port"]), Err(CliError::MissingPortValue));
    assert_eq!(
      parse_args(["--port", "abc"]),
      Err(CliError::InvalidPort { value: "abc".to_owned() })
    );
    assert_eq!(
      parse_args(["--port", "70000"]),
      Err(CliError::InvalidPort { value: "70000".to_owned() })
    );
    assert_eq!(parse_args(["--port=3000", "--port=3001"]), Err(CliError::DuplicatePort));
    assert_eq!(
      parse_args(["--unknown"]),
      Err(CliError::UnrecognizedArgument { arg: "--unknown".to_owned() })
    );
  }
}
