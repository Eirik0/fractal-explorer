use super::{check_css_file, check_css_vfs};
use crate::diagnostics::RepoPath;
use crate::vfs::RepoVfs;

#[test]
fn cross_file_var_parity_resolves_in_vfs_and_check_file() {
  let vfs = RepoVfs::from_utf8_memory([
    ("ui/tokens.css", ":root { --accent: #09f; }\n"),
    ("ui/app.css", ".btn { color: var(--accent); background: var(--ghost); }\n"),
  ]);

  let mut full_diags = Vec::new();
  check_css_vfs(&vfs, &mut full_diags).unwrap();
  assert_eq!(full_diags.len(), 1);
  assert_eq!(full_diags[0].file.as_str(), "ui/app.css");
  assert_eq!(full_diags[0].rule, "css-var-parity");
  assert!(full_diags[0].message.contains("--ghost"));
  assert!(full_diags[0].span.is_some());

  let mut single_diags = Vec::new();
  check_css_file(&vfs, &RepoPath::new("ui/app.css"), &mut single_diags).unwrap();
  assert_eq!(single_diags, full_diags);
}

#[test]
fn check_file_skips_neighbor_css_errors_while_preserving_cross_file_tokens() {
  let vfs = RepoVfs::from_utf8_memory([
    ("ui/tokens.css", ":root { --accent: #FFF; }\n"),
    ("ui/app.css", ".btn { color: var(--accent); }\n"),
  ]);

  let mut single_diags = Vec::new();
  check_css_file(&vfs, &RepoPath::new("ui/app.css"), &mut single_diags).unwrap();
  assert!(single_diags.is_empty(), "unexpected diagnostics: {single_diags:?}");
}
