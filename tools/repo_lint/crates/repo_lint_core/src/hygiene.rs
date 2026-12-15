//! Test-block, hermetic-test, comment, tuple-return, and suppression hygiene gates.

mod comments;
mod css;
mod html;
mod rust;
mod ts;

use std::collections::BTreeSet;
use std::path::Path;

pub use self::comments::is_test_like_path;
pub(crate) use self::comments::scan_rust_comments;
use self::css::{check_css_file, check_css_vfs};
use self::html::check_html_hygiene;
use self::rust::{CrateMountMap, RustHygieneContext, check_rust_hygiene};
pub use self::rust::{has_cfg_test_attrs, item_is_cfg_test};
use self::ts::check_ts_hygiene;
pub use self::ts::is_allowed_ts_boundary_suppression;
use crate::config::RepoLintConfig;
use crate::diagnostics::{Diagnostic, LintError, normalize_rel_path};
use crate::vfs::RepoVfs;

/// Run comment, CSS, Rust, and TypeScript hygiene checks across `vfs`.
///
/// # Errors
///
/// Returns `LintError` when a source file in `vfs` is not valid UTF-8.
pub fn check_hygiene(vfs: &RepoVfs, cfg: &RepoLintConfig) -> Result<Vec<Diagnostic>, LintError> {
  let files = vfs.files();
  let mut diags = Vec::new();
  let mut mounted_paths_by_crate = CrateMountMap::new();
  let crate_roots = collect_crate_roots(files);
  let rust_ctx = RustHygieneContext { cfg, crate_roots: &crate_roots };

  for rel in files {
    check_single_hygiene_file(vfs, rel, &rust_ctx, &mut mounted_paths_by_crate, &mut diags)?;
  }
  check_css_vfs(vfs, &mut diags)?;
  Ok(diags)
}

pub(crate) fn check_hygiene_file(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
  rel_path: &str,
) -> Result<Vec<Diagnostic>, LintError> {
  let norm = normalize_rel_path(rel_path);
  if !vfs.is_file(&norm) {
    return Ok(Vec::new());
  }
  let mut diags = Vec::new();
  let mut mounted_paths_by_crate = CrateMountMap::new();
  let crate_roots = collect_crate_roots(vfs.files());
  let rust_ctx = RustHygieneContext { cfg, crate_roots: &crate_roots };
  check_single_hygiene_file(vfs, &norm, &rust_ctx, &mut mounted_paths_by_crate, &mut diags)?;
  check_css_file(vfs, &norm, &mut diags)?;
  Ok(diags)
}

fn collect_crate_roots(files: &[String]) -> BTreeSet<String> {
  files.iter().filter_map(|rel| rel.strip_suffix("/Cargo.toml")).map(str::to_owned).collect()
}

fn check_single_hygiene_file(
  vfs: &RepoVfs,
  rel: &str,
  rust_ctx: &RustHygieneContext<'_>,
  mounted_paths_by_crate: &mut CrateMountMap,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("rs")) {
    let content = vfs.read_utf8(rel)?;
    check_rust_hygiene(rel, content, rust_ctx, mounted_paths_by_crate, diags);
  } else if Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ts")) {
    let content = vfs.read_utf8(rel)?;
    check_ts_hygiene(rel, content, rust_ctx.cfg, diags);
  } else if Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("html")) {
    let content = vfs.read_utf8(rel)?;
    check_html_hygiene(rel, content, diags);
  }
  Ok(())
}

#[cfg(test)]
#[path = "hygiene_test.rs"]
mod tests;
