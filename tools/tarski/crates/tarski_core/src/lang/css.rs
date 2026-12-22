//! Zero-dependency native CSS analyzer wired into both `check_vfs_raw` and `check_file`.

mod lexer;
mod order;
mod parser;
mod rules;

use std::collections::BTreeSet;
use std::path::Path;

use self::parser::parse_stylesheet;
use self::rules::{CssVarUsage, analyze_stylesheet, check_var_parity, collect_defined_vars};
use crate::diagnostics::{Diagnostic, LintError, RepoPath};
use crate::vfs::RepoVfs;

/// Run all CSS checks across every `.css` file in `vfs`, including cross-file `var(--*)` parity.
///
/// # Errors
///
/// Returns `LintError` when a `.css` file in `vfs` is not valid UTF-8.
pub(super) fn check_css_vfs(vfs: &RepoVfs, diags: &mut Vec<Diagnostic>) -> Result<(), LintError> {
  let mut parsed_files: Vec<(&RepoPath, &str, CssVarUsage)> = Vec::new();
  let mut all_defined = BTreeSet::new();

  for rel in vfs.files() {
    if !is_css_path(rel.as_str()) {
      continue;
    }
    let content = vfs.read_utf8(rel)?;
    let sheet = parse_stylesheet(content);
    let usage = analyze_stylesheet(rel, content, &sheet, diags);
    all_defined.extend(usage.defined.iter().cloned());
    parsed_files.push((rel, content, usage));
  }

  for (rel, content, usage) in parsed_files {
    check_var_parity(rel, content, &usage.references, &all_defined, diags);
  }
  Ok(())
}

/// Run single-file CSS checks for `rel`, resolving `var(--*)` against all `.css` files in `vfs`.
///
/// # Errors
///
/// Returns `LintError` when a `.css` file in `vfs` is not valid UTF-8.
pub(super) fn check_css_file(
  vfs: &RepoVfs,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !is_css_path(rel.as_str()) {
    return Ok(());
  }
  let content = vfs.read_utf8(rel)?;
  let sheet = parse_stylesheet(content);
  let usage = analyze_stylesheet(rel, content, &sheet, diags);

  let mut all_defined = usage.defined;
  if !usage.references.is_empty() {
    for other in vfs.files() {
      if other == rel || !is_css_path(other.as_str()) {
        continue;
      }
      let other_src = vfs.read_utf8(other)?;
      let other_sheet = parse_stylesheet(other_src);
      collect_defined_vars(&other_sheet, &mut all_defined);
    }
  }
  check_var_parity(rel, content, &usage.references, &all_defined, diags);
  Ok(())
}

fn is_css_path(rel: &str) -> bool {
  Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("css"))
}

#[cfg(test)]
#[path = "css_test.rs"]
mod tests;
