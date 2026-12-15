//! Test-block, hermetic-test, comment, tuple-return, and suppression hygiene gates.

mod comments;
mod rust;
mod ts;

use std::collections::BTreeSet;
use std::path::Path;

pub use self::comments::is_test_like_path;
pub(crate) use self::comments::scan_rust_comments;
use self::rust::{CrateMountMap, RustHygieneContext, check_rust_hygiene};
pub use self::rust::{has_cfg_test_attrs, item_is_cfg_test};
use self::ts::check_ts_hygiene;
pub use self::ts::is_allowed_ts_boundary_suppression;
use crate::config::RepoLintConfig;
use crate::diagnostics::{Diagnostic, LintError};
use crate::vfs::RepoVfs;

/// Run comment, Rust, and TypeScript hygiene checks across `vfs`.
///
/// # Errors
///
/// Returns `LintError` when a source file in `vfs` is not valid UTF-8.
pub fn check_hygiene(vfs: &RepoVfs, cfg: &RepoLintConfig) -> Result<Vec<Diagnostic>, LintError> {
  let files = vfs.files();
  let mut diags = Vec::new();
  let mut mounted_paths_by_crate = CrateMountMap::new();
  let crate_roots: BTreeSet<String> =
    files.iter().filter_map(|rel| rel.strip_suffix("/Cargo.toml")).map(str::to_owned).collect();
  let rust_ctx = RustHygieneContext { cfg, crate_roots: &crate_roots };

  for rel in files {
    if Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("rs")) {
      let content = vfs.read_utf8(rel)?;
      check_rust_hygiene(rel, content, &rust_ctx, &mut mounted_paths_by_crate, &mut diags);
    } else if Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ts")) {
      let content = vfs.read_utf8(rel)?;
      check_ts_hygiene(rel, content, cfg, &mut diags);
    }
  }
  Ok(diags)
}

#[cfg(test)]
#[path = "hygiene_test.rs"]
mod tests;
