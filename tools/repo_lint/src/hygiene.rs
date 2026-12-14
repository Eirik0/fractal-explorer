//! Test-block, hermetic-test, comment, tuple-return, and suppression hygiene gates.

mod comments;
mod rust;
mod ts;

use std::collections::BTreeSet;
use std::path::Path;

pub(crate) use self::comments::{is_test_like_path, scan_rust_comments};
use self::rust::{CrateMountMap, RustHygieneContext, check_rust_hygiene};
pub(crate) use self::rust::{has_cfg_test_attrs, item_is_cfg_test};
use self::ts::check_ts_hygiene;
pub(crate) use self::ts::is_allowed_ts_boundary_suppression;
use crate::config::{Diagnostic, LintError, RepoLintConfig};
use crate::repo_io::read_utf8;

pub(crate) fn check_hygiene(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
) -> Result<Vec<Diagnostic>, LintError> {
  let mut diags = Vec::new();
  let mut mounted_paths_by_crate = CrateMountMap::new();
  let crate_roots: BTreeSet<String> =
    files.iter().filter_map(|rel| rel.strip_suffix("/Cargo.toml")).map(str::to_owned).collect();
  let rust_ctx = RustHygieneContext { cfg, crate_roots: &crate_roots };

  for rel in files {
    if Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("rs")) {
      let content = read_utf8(&repo_root.join(rel))?;
      check_rust_hygiene(rel, &content, &rust_ctx, &mut mounted_paths_by_crate, &mut diags);
    } else if Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ts")) {
      let content = read_utf8(&repo_root.join(rel))?;
      check_ts_hygiene(rel, &content, cfg, &mut diags);
    }
  }
  Ok(diags)
}

#[cfg(test)]
#[path = "hygiene_test.rs"]
mod tests;
