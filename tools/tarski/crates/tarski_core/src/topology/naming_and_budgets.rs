//! Filename, barrel, grab-bag stem, file-budget, directory-stem, empty-dir, and directory-naming
//! verifiers.

use crate::config::{TarskiConfig, collect_directory_stems, has_ext};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::vfs::RepoVfs;

pub(super) fn check_filenames_barrels_and_extensions(
  cfg: &TarskiConfig,
  files: &[RepoPath],
  diags: &mut Vec<Diagnostic>,
) {
  for rel in files {
    let file_name = rel.file_name();
    if cfg.general.banned_extensions.iter().any(|ext| file_name.ends_with(ext)) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "banned-extension",
        format!("File '{rel}' uses a banned extension; use strict `.ts` / `.rs` / `.py`."),
      ));
      continue;
    }
    if cfg.general.banned_barrel_filenames.iter().any(|b| b == file_name) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "banned-barrel",
        format!("Barrel entrypoint '{file_name}' is banned; use `plugin.ts` or direct modules."),
      ));
    }
    if is_code_file(file_name) && has_banned_hub_segment(file_name, &cfg.general.banned_hub_stems) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "banned-hub-stem",
        format!(
          "Grab-bag hub stem in '{file_name}' is banned; name the specific domain responsibility."
        ),
      ));
    }
    if is_code_file(file_name) && !is_valid_code_filename(file_name) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "filename-snake-case",
        format!("Code filename '{file_name}' must use a `snake_case` stem."),
      ));
    }
  }
}

pub(super) fn check_file_budgets(vfs: &RepoVfs, cfg: &TarskiConfig, diags: &mut Vec<Diagnostic>) {
  if cfg.general.max_file_bytes.is_none() && cfg.general.max_file_lines.is_none() {
    return;
  }
  for rel in vfs.files() {
    check_single_file_budget(vfs, cfg, rel, diags);
  }
}

pub(super) fn check_single_file_budget(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) {
  let max_bytes = cfg.general.max_file_bytes;
  let max_lines = cfg.general.max_file_lines;
  if (max_bytes.is_none() && max_lines.is_none()) || is_file_budget_exempt(rel, cfg) {
    return;
  }
  let Some(raw_bytes) = vfs.read_bytes(rel) else {
    return;
  };
  if let Some(limit) = max_bytes
    && raw_bytes.len() > limit
  {
    diags.push(Diagnostic::error(
      rel,
      1,
      "file-budget",
      format!(
        "File '{rel}' is {} bytes (> {limit}-byte `read_file` window ceiling); split along a cohesive domain seam.",
        raw_bytes.len()
      ),
    ));
  }
  if let Some(limit) = max_lines
    && let Ok(text) = std::str::from_utf8(raw_bytes)
  {
    let line_count = text.lines().count();
    if line_count > limit {
      diags.push(Diagnostic::error(
        rel,
        1,
        "file-budget",
        format!(
          "File '{rel}' has {line_count} lines (> {limit}-line `read_file` window ceiling); split along a cohesive domain seam."
        ),
      ));
    }
  }
}

pub(super) fn check_directory_stems_and_empty_dirs(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) {
  let stems_by_dir = collect_directory_stems(vfs.files(), cfg);
  let cap = cfg.general.max_directory_stems;
  for (dir, stems) in stems_by_dir {
    if stems.len() > cap {
      diags.push(Diagnostic::error(
        &dir,
        1,
        "directory-stems",
        format!(
          "Directory '{dir}' has {} logical stems (> {cap}-stem ceiling); split along a domain sub-concept.",
          stems.len()
        ),
      ));
    }
  }

  for empty_dir in vfs.empty_dirs() {
    let empty_str = empty_dir.as_str();
    let watched = cfg.topology.checked_dir_roots.iter().any(|root| {
      empty_str
        .strip_prefix(root.as_str())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    if watched {
      diags.push(Diagnostic::error(
        empty_dir,
        1,
        "no-empty-directory",
        format!("Empty directory '{empty_dir}' is forbidden."),
      ));
    }
  }
}

pub(super) fn check_directory_naming(vfs: &RepoVfs, diags: &mut Vec<Diagnostic>) {
  for dir in vfs.dirs() {
    if let Some(message) = validate_directory_segment(vfs, dir.as_str()) {
      diags.push(Diagnostic::error(dir, 1, "dir-naming", message));
    }
  }
}

pub(super) fn check_directory_naming_for_file(
  vfs: &RepoVfs,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) {
  let Some((parent_chain, _)) = rel.as_str().rsplit_once('/') else {
    return;
  };
  let mut prefix = String::with_capacity(parent_chain.len());
  for seg in parent_chain.split('/') {
    if !prefix.is_empty() {
      prefix.push('/');
    }
    prefix.push_str(seg);
    if let Some(message) = validate_directory_segment(vfs, &prefix) {
      diags.push(
        Diagnostic::error(rel, 1, "dir-naming", message)
          .with_waiver_target(&RepoPath::new(&prefix)),
      );
    }
  }
}

fn is_code_file(file_name: &str) -> bool {
  has_ext(file_name, "py") || has_ext(file_name, "rs") || has_ext(file_name, "ts")
}

fn has_banned_hub_segment(file_name: &str, banned: &[String]) -> bool {
  let without_ext = strip_known_code_ext(file_name);
  let base = without_ext.strip_suffix("_test").unwrap_or(without_ext);
  base.split(['.', '_']).any(|seg| banned.iter().any(|b| b == seg))
}

fn is_valid_code_filename(file_name: &str) -> bool {
  if matches!(file_name, "__init__.py" | "__main__.py")
    || file_name.ends_with(".config.ts")
    || file_name.ends_with(".d.ts")
  {
    return true;
  }
  let stem = strip_known_code_ext(file_name);
  !stem.is_empty()
    && stem.chars().next().is_some_and(|ch| ch.is_ascii_lowercase())
    && stem.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

fn strip_known_code_ext(file_name: &str) -> &str {
  file_name
    .strip_suffix(".d.ts")
    .or_else(|| file_name.strip_suffix(".ts"))
    .or_else(|| file_name.strip_suffix(".rs"))
    .or_else(|| file_name.strip_suffix(".py"))
    .unwrap_or(file_name)
}

fn is_file_budget_exempt(rel: &RepoPath, cfg: &TarskiConfig) -> bool {
  let file_name = rel.file_name();
  matches!(file_name, "Cargo.lock" | "package-lock.json" | "uv.lock" | "mise.lock")
    || rel.as_str() == ".github/workflows/ci.yaml"
    || cfg.contracts.iter().any(|c| &c.output == rel)
}

fn validate_directory_segment(vfs: &RepoVfs, dir_rel: &str) -> Option<String> {
  let (ancestors, seg) = match dir_rel.rsplit_once('/') {
    Some((parent, leaf)) => (Some(parent), leaf),
    None => (None, dir_rel),
  };
  let inside_code_tree = ancestors.is_some_and(|parent| {
    parent.split('/').any(|part| matches!(part, "benches" | "examples" | "src" | "tests"))
  });
  let is_cargo_or_py_pkg = vfs.find_file(&format!("{dir_rel}/Cargo.toml")).is_some()
    || vfs.find_file(&format!("{dir_rel}/__init__.py")).is_some();
  if inside_code_tree || seg.ends_with("_test") || is_cargo_or_py_pkg {
    if !is_snake_dir_segment(seg) {
      return Some(format!(
        "Directory '{dir_rel}' must use `snake_case` segment '{seg}' (Cargo/Python package, `src/`/`tests/` module tree, or `*_test` suite)."
      ));
    }
    return None;
  }

  let candidate = if ancestors.is_none() { seg.strip_prefix('.').unwrap_or(seg) } else { seg };
  if !is_kebab_dir_segment(candidate) {
    return Some(format!(
      "Directory '{dir_rel}' must use `kebab-case` segment '{seg}' outside Cargo/Python packages and `src/`/`tests/` trees."
    ));
  }
  None
}

fn is_snake_dir_segment(seg: &str) -> bool {
  !seg.is_empty()
    && seg.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
    && !seg.ends_with('_')
    && !seg.contains("__")
    && seg.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_kebab_dir_segment(seg: &str) -> bool {
  !seg.is_empty()
    && seg.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
    && !seg.ends_with('-')
    && !seg.contains("--")
    && seg.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
