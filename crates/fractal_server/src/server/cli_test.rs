use super::*;

#[test]
fn version_is_non_empty_semver() {
  let parts: Vec<&str> = VERSION.split('.').collect();
  assert_eq!(parts.len(), 3, "expected MAJOR.MINOR.PATCH version, got {VERSION}");
  for part in parts {
    assert!(part.parse::<u32>().is_ok(), "non-numeric semver component in {VERSION}");
  }
}

#[test]
fn parse_args_defaults_and_flags() {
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
fn cli_option_mode_predicates() {
  let default_options = ServerCliOptions { port: None, no_open: false };
  assert!(default_options.uses_single_instance());
  assert!(default_options.uses_idle_exit());

  let explicit_port = ServerCliOptions { port: Some(4000), no_open: false };
  assert!(!explicit_port.uses_single_instance());
  assert!(explicit_port.uses_idle_exit());

  let dev_supervised = ServerCliOptions { port: Some(3000), no_open: true };
  assert!(!dev_supervised.uses_single_instance());
  assert!(!dev_supervised.uses_idle_exit());
}

#[test]
fn parse_args_rejects_invalid_and_duplicate_inputs() {
  assert_eq!(parse_args(["--port"]), Err(CliError::MissingPortValue));
  assert_eq!(parse_args(["--port", "abc"]), Err(CliError::InvalidPort { value: "abc".to_owned() }));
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
