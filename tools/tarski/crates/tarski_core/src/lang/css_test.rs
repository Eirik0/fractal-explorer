use super::{check_css_file, check_css_vfs};
use crate::diagnostics::RepoPath;
use crate::vfs::RepoVfs;

#[test]
fn cross_file_var_parity_resolves_in_vfs_and_check_file() {
  let vfs = RepoVfs::from_utf8_memory([
    ("ui/tokens.css", ":root { --accent: #09f; }\n"),
    ("ui/app.css", ".btn { color: var(--accent); background: var(--ghost); }\n"),
  ]);

  let mut full_diagnostics = Vec::new();
  check_css_vfs(&vfs, &mut full_diagnostics).unwrap();
  assert_eq!(full_diagnostics.len(), 1);
  assert_eq!(full_diagnostics[0].file.as_str(), "ui/app.css");
  assert_eq!(full_diagnostics[0].rule, "css-var-parity");
  assert!(full_diagnostics[0].message.contains("--ghost"));
  assert!(full_diagnostics[0].span.is_some());

  let mut single_diagnostics = Vec::new();
  check_css_file(&vfs, &RepoPath::new("ui/app.css"), &mut single_diagnostics).unwrap();
  assert_eq!(single_diagnostics, full_diagnostics);
}

#[test]
fn check_file_skips_neighbor_css_errors_while_preserving_cross_file_tokens() {
  let vfs = RepoVfs::from_utf8_memory([
    ("ui/tokens.css", ":root { --accent: #FFF; }\n"),
    ("ui/app.css", ".btn { color: var(--accent); }\n"),
  ]);

  let mut single_diagnostics = Vec::new();
  check_css_file(&vfs, &RepoPath::new("ui/app.css"), &mut single_diagnostics).unwrap();
  assert!(single_diagnostics.is_empty(), "unexpected diagnostics: {single_diagnostics:?}");
}
