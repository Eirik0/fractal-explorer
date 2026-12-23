//! Zero-dependency native CSS analyzer wired into both `check_vfs_raw` and `check_file`.

mod lexer;
mod order;
mod parser;
mod rules;

use std::collections::BTreeSet;

use self::parser::parse_stylesheet;
use self::rules::{CssVarUsage, analyze_stylesheet, check_var_parity, collect_defined_vars};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::vfs::RepoVfs;

/// Run all CSS checks across every `.css` file in `vfs`, including cross-file `var(--*)` parity.
///
/// # Errors
///
/// Returns `TarskiError` when a `.css` file in `vfs` is not valid UTF-8.
pub(super) fn check_css_vfs(
  vfs: &RepoVfs,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let mut parsed_files: Vec<(&RepoPath, &str, CssVarUsage)> = Vec::new();
  let mut all_defined = BTreeSet::new();

  for path in vfs.files() {
    if !path.has_extension("css") {
      continue;
    }
    let content = vfs.read_utf8(path)?;
    let sheet = parse_stylesheet(content);
    let usage = analyze_stylesheet(path, content, &sheet, diagnostics);
    all_defined.extend(usage.defined.iter().cloned());
    parsed_files.push((path, content, usage));
  }

  for (path, content, usage) in parsed_files {
    check_var_parity(path, content, &usage.references, &all_defined, diagnostics);
  }
  Ok(())
}

/// Run single-file CSS checks for `path`, resolving `var(--*)` against all `.css` files in `vfs`.
///
/// # Errors
///
/// Returns `TarskiError` when a `.css` file in `vfs` is not valid UTF-8.
pub(super) fn check_css_file(
  vfs: &RepoVfs,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if !path.has_extension("css") {
    return Ok(());
  }
  let content = vfs.read_utf8(path)?;
  let sheet = parse_stylesheet(content);
  let usage = analyze_stylesheet(path, content, &sheet, diagnostics);

  let mut all_defined = usage.defined;
  if !usage.references.is_empty() {
    for other in vfs.files() {
      if other == path || !other.has_extension("css") {
        continue;
      }
      let other_source = vfs.read_utf8(other)?;
      let other_sheet = parse_stylesheet(other_source);
      collect_defined_vars(&other_sheet, &mut all_defined);
    }
  }
  check_var_parity(path, content, &usage.references, &all_defined, diagnostics);
  Ok(())
}

#[cfg(test)]
#[path = "css_test.rs"]
mod tests;
