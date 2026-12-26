//! Filename, barrel, grab-bag stem, file-budget, directory-stem, empty-dir, and directory-naming
//! verifiers.

use crate::config::{TarskiConfig, collect_dir_stems, has_extension};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::comments::is_test_case_filename;
use crate::rules::naming::CompiledNamingPolicy;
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
    if is_code_file(file_name)
      && !is_test_case_filename(file_path.as_str())
      && has_reserved_test_segment(file_name)
    {
      diagnostics.push(Diagnostic::error(
        file_path,
        1,
        "filename-reserved-test-segment",
        format!(
          "Non-test code filename '{file_name}' must not contain `_test` or `_tests` segments; reserve them for `<stem>_test.*` test suites."
        ),
      ));
    }
    if is_code_file(file_name)
      && let Some(stem) = naming_checked_code_stem(file_name)
      && let Some(policy) = CompiledNamingPolicy::for_path(&config.naming, file_path)
    {
      let checked_stem = if is_test_case_filename(file_path.as_str()) {
        stem.strip_suffix("_test").unwrap_or(stem)
      } else {
        stem
      };
      if !checked_stem.is_empty() {
        policy.check_identifier(1, None, checked_stem, diagnostics);
      }
    } else if let Some(stem) = naming_checked_non_code_stem(file_name)
      && let Some(policy) = CompiledNamingPolicy::for_path(&config.naming, file_path)
    {
      policy.check_path_segment(file_path, None, stem, diagnostics);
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

pub(super) fn check_dir_naming(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) {
  for dir in vfs.dirs() {
    if let Some(message) = validate_dir_segment(vfs, dir.as_str()) {
      diagnostics.push(Diagnostic::error(dir, 1, "dir-naming", message));
    }
    check_dir_segment_naming(config, dir, dir, None, diagnostics);
  }
}

pub(super) fn check_dir_naming_for_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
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
    check_dir_segment_naming(config, path, &dir_path, Some(&dir_path), diagnostics);
  }
}

fn check_dir_segment_naming(
  config: &TarskiConfig,
  report_file: &RepoPath,
  dir_path: &RepoPath,
  waiver_target: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let segment = dir_path.as_str().rsplit_once('/').map_or(dir_path.as_str(), |(_, leaf)| leaf);
  if segment.starts_with('.') || config.naming.allowed_directories.contains(segment) {
    return;
  }
  let checked_segment = if segment.len() > "_test".len() {
    segment.strip_suffix("_test").unwrap_or(segment)
  } else {
    segment
  };
  if !checked_segment.is_empty()
    && let Some(policy) = CompiledNamingPolicy::for_path(&config.naming, dir_path)
  {
    policy.check_path_segment(report_file, waiver_target, checked_segment, diagnostics);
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

fn has_reserved_test_segment(file_name: &str) -> bool {
  let Some(stem) = naming_checked_code_stem(file_name) else {
    return false;
  };
  stem.split('_').skip(1).any(|segment| matches!(segment, "test" | "tests"))
}

fn naming_checked_code_stem(file_name: &str) -> Option<&str> {
  if matches!(file_name, "__init__.py" | "__main__.py") || file_name.ends_with(".d.ts") {
    return None;
  }
  let without_extension = strip_known_code_extension(file_name);
  let stem = without_extension.strip_suffix(".config").unwrap_or(without_extension);
  (!stem.is_empty()).then_some(stem)
}

fn naming_checked_non_code_stem(file_name: &str) -> Option<&str> {
  if file_name.starts_with('.') {
    return None;
  }
  let (stem, extension) = file_name.rsplit_once('.')?;
  if !matches!(extension, "css" | "html" | "md" | "svg" | "txt" | "yaml" | "yml") {
    return None;
  }
  (!stem.is_empty()).then_some(stem)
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
    || config.general.is_binary_asset(path)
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

  let is_cargo_workspace_dot_dir = segment == ".cargo"
    && ancestors.is_some_and(|parent| vfs.find_file(&format!("{parent}/Cargo.toml")).is_some());
  let candidate = if ancestors.is_none() || is_cargo_workspace_dot_dir {
    segment.strip_prefix('.').unwrap_or(segment)
  } else {
    segment
  };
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

#[cfg(test)]
#[path = "naming_and_budgets_test.rs"]
mod tests;
