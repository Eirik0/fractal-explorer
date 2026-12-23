//! Filename, barrel, grab-bag stem, file-budget, directory-stem, empty-dir, and directory-naming
//! verifiers.

use crate::config::{TarskiConfig, collect_dir_stems, has_extension};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::vfs::RepoVfs;

pub(super) fn check_filenames_barrels_and_extensions(
  config: &TarskiConfig,
  files: &[RepoPath],
  diagnostics: &mut Vec<Diagnostic>,
) {
  for file_path in files {
    let file_name = file_path.file_name();
    if config.general.banned_extensions.iter().any(|extension| file_name.ends_with(extension)) {
      diagnostics.push(Diagnostic::error(
        file_path,
        1,
        "banned-extension",
        format!("File '{file_path}' uses a banned extension; use strict `.ts` / `.rs` / `.py`."),
      ));
      continue;
    }
    if config.general.banned_barrel_filenames.iter().any(|b| b == file_name) {
      diagnostics.push(Diagnostic::error(
        file_path,
        1,
        "banned-barrel",
        format!("Barrel entrypoint '{file_name}' is banned; use `plugin.ts` or direct modules."),
      ));
    }
    if is_code_file(file_name)
      && has_banned_hub_segment(file_name, &config.general.banned_hub_stems)
    {
      diagnostics.push(Diagnostic::error(
        file_path,
        1,
        "banned-hub-stem",
        format!(
          "Grab-bag hub stem in '{file_name}' is banned; name the specific domain responsibility."
        ),
      ));
    }
    if is_code_file(file_name) && !is_valid_code_filename(file_name) {
      diagnostics.push(Diagnostic::error(
        file_path,
        1,
        "filename-snake-case",
        format!("Code filename '{file_name}' must use a `snake_case` stem."),
      ));
    }
  }
}

pub(super) fn check_file_budgets(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if config.general.max_file_bytes.is_none() && config.general.max_file_lines.is_none() {
    return;
  }
  for path in vfs.files() {
    check_single_file_budget(vfs, config, path, diagnostics);
  }
}

pub(super) fn check_single_file_budget(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let max_bytes = config.general.max_file_bytes;
  let max_lines = config.general.max_file_lines;
  if (max_bytes.is_none() && max_lines.is_none()) || is_file_budget_exempt(path, config) {
    return;
  }
  let Some(raw_bytes) = vfs.read_bytes(path) else {
    return;
  };
  if let Some(limit) = max_bytes
    && raw_bytes.len() > limit
  {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "file-budget",
      format!(
        "File '{path}' is {} bytes (> {limit}-byte `read_file` window ceiling); split along a cohesive domain seam.",
        raw_bytes.len()
      ),
    ));
  }
  if let Some(limit) = max_lines
    && let Ok(text) = std::str::from_utf8(raw_bytes)
  {
    let line_count = text.lines().count();
    if line_count > limit {
      diagnostics.push(Diagnostic::error(
        path,
        1,
        "file-budget",
        format!(
          "File '{path}' has {line_count} lines (> {limit}-line `read_file` window ceiling); split along a cohesive domain seam."
        ),
      ));
    }
  }
}

pub(super) fn check_dir_stems_and_empty_dirs(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let stems_by_dir = collect_dir_stems(vfs.files(), config);
  let cap = config.general.max_dir_stems;
  for (dir, stems) in stems_by_dir {
    if stems.len() > cap {
      diagnostics.push(Diagnostic::error(
        &dir,
        1,
        "dir-stems",
        format!(
          "Directory '{dir}' has {} logical stems (> {cap}-stem ceiling); split along a domain sub-concept.",
          stems.len()
        ),
      ));
    }
  }

  for empty_dir in vfs.empty_dirs() {
    let empty_str = empty_dir.as_str();
    let watched = config.topology.checked_dir_roots.iter().any(|root| {
      empty_str
        .strip_prefix(root.as_str())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    if watched {
      diagnostics.push(Diagnostic::error(
        empty_dir,
        1,
        "no-empty-dir",
        format!("Empty directory '{empty_dir}' is forbidden."),
      ));
    }
  }
}

pub(super) fn check_dir_naming(vfs: &RepoVfs, diagnostics: &mut Vec<Diagnostic>) {
  for dir in vfs.dirs() {
    if let Some(message) = validate_dir_segment(vfs, dir.as_str()) {
      diagnostics.push(Diagnostic::error(dir, 1, "dir-naming", message));
    }
  }
}

pub(super) fn check_dir_naming_for_file(
  vfs: &RepoVfs,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some((parent_chain, _)) = path.as_str().rsplit_once('/') else {
    return;
  };
  let mut prefix = String::with_capacity(parent_chain.len());
  for segment in parent_chain.split('/') {
    if !prefix.is_empty() {
      prefix.push('/');
    }
    prefix.push_str(segment);
    let dir_path = RepoPath::new(&prefix);
    if let Some(message) = validate_dir_segment(vfs, &prefix) {
      diagnostics
        .push(Diagnostic::error(path, 1, "dir-naming", message).with_waiver_target(&dir_path));
    }
  }
}

fn is_code_file(file_name: &str) -> bool {
  has_extension(file_name, "py") || has_extension(file_name, "rs") || has_extension(file_name, "ts")
}

fn has_banned_hub_segment(file_name: &str, banned: &[String]) -> bool {
  let without_extension = strip_known_code_extension(file_name);
  let base = without_extension.strip_suffix("_test").unwrap_or(without_extension);
  base.split(['.', '_']).any(|segment| banned.iter().any(|b| b == segment))
}

fn is_valid_code_filename(file_name: &str) -> bool {
  if matches!(file_name, "__init__.py" | "__main__.py")
    || file_name.ends_with(".config.ts")
    || file_name.ends_with(".d.ts")
  {
    return true;
  }
  let stem = strip_known_code_extension(file_name);
  !stem.is_empty()
    && stem.chars().next().is_some_and(|character| character.is_ascii_lowercase())
    && stem.chars().all(|character| {
      character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
    })
}

fn strip_known_code_extension(file_name: &str) -> &str {
  file_name
    .strip_suffix(".d.ts")
    .or_else(|| file_name.strip_suffix(".ts"))
    .or_else(|| file_name.strip_suffix(".rs"))
    .or_else(|| file_name.strip_suffix(".py"))
    .unwrap_or(file_name)
}

fn is_file_budget_exempt(path: &RepoPath, config: &TarskiConfig) -> bool {
  let file_name = path.file_name();
  matches!(file_name, "Cargo.lock" | "package-lock.json" | "uv.lock" | "mise.lock")
    || path.as_str() == ".github/workflows/ci.yaml"
    || config.contracts.iter().any(|c| &c.output == path)
}

fn validate_dir_segment(vfs: &RepoVfs, dir_path: &str) -> Option<String> {
  let (ancestors, segment) = match dir_path.rsplit_once('/') {
    Some((parent, leaf)) => (Some(parent), leaf),
    None => (None, dir_path),
  };
  let inside_code_tree = ancestors.is_some_and(|parent| {
    parent.split('/').any(|part| matches!(part, "benches" | "examples" | "src" | "tests"))
  });
  let is_cargo_or_py_package = vfs.find_file(&format!("{dir_path}/Cargo.toml")).is_some()
    || vfs.find_file(&format!("{dir_path}/__init__.py")).is_some();
  if inside_code_tree || segment.ends_with("_test") || is_cargo_or_py_package {
    if !is_snake_dir_segment(segment) {
      return Some(format!(
        "Directory '{dir_path}' must use `snake_case` segment '{segment}' (Cargo/Python package, `src/`/`tests/` module tree, or `*_test` suite)."
      ));
    }
    return None;
  }

  let candidate =
    if ancestors.is_none() { segment.strip_prefix('.').unwrap_or(segment) } else { segment };
  if !is_kebab_dir_segment(candidate) {
    return Some(format!(
      "Directory '{dir_path}' must use `kebab-case` segment '{segment}' outside Cargo/Python packages and `src/`/`tests/` trees."
    ));
  }
  None
}

fn is_snake_dir_segment(segment: &str) -> bool {
  !segment.is_empty()
    && segment.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
    && !segment.ends_with('_')
    && !segment.contains("__")
    && segment.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_kebab_dir_segment(segment: &str) -> bool {
  !segment.is_empty()
    && segment.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
    && !segment.ends_with('-')
    && !segment.contains("--")
    && segment.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
