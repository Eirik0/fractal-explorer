use std::error::Error;
use std::path::PathBuf;

use super::{Diagnostic, LintError, normalize_rel_path};

#[test]
fn diagnostic_normalizes_paths_clamps_line_and_chains_io_error_source() {
  let diag = Diagnostic::error("./src\\lib.rs", 0, "sample-rule", "msg");
  assert_eq!(diag.file, "src/lib.rs");
  assert_eq!(diag.line, 1);
  assert_eq!(normalize_rel_path("/tools\\repo_lint/Cargo.toml"), "tools/repo_lint/Cargo.toml");

  let io_err = LintError::Io {
    path: PathBuf::from("repo_lint.toml"),
    source: std::io::Error::new(std::io::ErrorKind::NotFound, "missing"),
  };
  assert!(io_err.source().is_some());
  let cfg_err = LintError::Config { message: "bad config".to_owned() };
  assert!(cfg_err.source().is_none());
}
