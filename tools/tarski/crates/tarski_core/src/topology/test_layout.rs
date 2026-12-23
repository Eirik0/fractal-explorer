//! Co-located `<stem>_test` sibling, single integration-test root, and `tsconfig` exclusion gates.

use std::collections::BTreeSet;

use oxc_allocator::Allocator;
use oxc_ast::ast::{ClassElement, Declaration, Expression, ModuleDeclaration, Statement};
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;
use syn::{ImplItem, Item};

use crate::config::{
  Stratum,
  TarskiConfig,
  classify_stratum,
  glob_matches,
  has_extension,
  strip_jsonc_comments,
};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError, normalize_relative_path};
use crate::lang::python_file_has_executable_code;
use crate::rules::comments::is_test_case_filename;
use crate::rules::{
  RULE_PROD_TEST_EXCLUSION,
  has_cfg_test_attributes,
  is_test_like_path,
  item_is_cfg_test,
};
use crate::vfs::RepoVfs;

pub(super) fn check_colocated_tests_and_it_roots(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  for path in vfs.files() {
    check_single_colocated_or_it_file(vfs, config, path, diagnostics)?;
  }
  Ok(())
}

pub(super) fn check_prod_tsconfig_test_exclusions(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  for tsconfig_path in &config.topology.production_tsconfigs {
    if let Some(path) = vfs.find_file(tsconfig_path.as_str()) {
      check_single_prod_tsconfig(vfs, path, diagnostics)?;
    }
  }
  Ok(())
}

pub(super) fn check_test_layout_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  check_single_colocated_or_it_file(vfs, config, path, diagnostics)?;
  if config.topology.production_tsconfigs.contains(path) {
    check_single_prod_tsconfig(vfs, path, diagnostics)?;
  }
  Ok(())
}

pub(super) fn stale_shell_entrypoint_reason(
  vfs: &RepoVfs,
  entry: &str,
) -> Result<Option<&'static str>, TarskiError> {
  let Some(path) = vfs.find_file(entry) else {
    return Ok(Some("does not exist in the repository"));
  };
  if is_test_like_path(path.as_str()) {
    return Ok(Some("is already a test path"));
  }
  if !is_executable_prod_file(vfs, path)? {
    return Ok(Some("contains no executable production code"));
  }
  if has_covering_test(vfs, path.as_str()) {
    return Ok(Some("already has a covering test"));
  }
  Ok(None)
}

pub(super) fn find_leaked_ts_test(
  vfs: &RepoVfs,
  owner_prefix: &str,
  includes: &[&str],
  excludes: &[&str],
) -> Option<String> {
  let mut targets = collect_included_ts_tests(vfs, owner_prefix, includes);
  targets.extend(synthesize_ts_test_probes(includes));
  targets.into_iter().find(|candidate| !matches_any_ts_glob(excludes, candidate))
}

pub(super) fn matches_ts_glob(pattern: &str, local_path: &str) -> bool {
  let clean = pattern.trim_start_matches("./").trim_end_matches('/');
  if glob_matches(clean, local_path) {
    return true;
  }
  if !clean.contains('*') && !clean.contains('?') {
    return glob_matches(&format!("{clean}/**"), local_path);
  }
  false
}

fn check_single_colocated_or_it_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let raw_path = path.as_str();
  let wrapped = format!("/{raw_path}");
  if classify_stratum(&config.targets, raw_path) == Some(Stratum::S1)
    && wrapped.contains("/tests/")
    && has_extension(raw_path, "rs")
  {
    let after_tests = wrapped.split_once("/tests/").map_or("", |(_, tail)| tail);
    if !after_tests.starts_with("it/") {
      diagnostics.push(Diagnostic::error(
        path,
        1,
        "single-it-root",
        "S1 Rust integration tests under `*/tests/` must consolidate into `tests/it/main.rs`.",
      ));
      return Ok(());
    }
  }

  if wrapped.contains("/testing/") {
    check_testing_dir_file(vfs, path, &wrapped, diagnostics);
    return Ok(());
  }

  if wrapped.ends_with("/testing.rs") {
    check_testing_router_file(vfs, path, &wrapped, diagnostics)?;
    return Ok(());
  }

  if is_rust_it_test_file(raw_path, &wrapped) {
    return Ok(());
  }

  if is_non_it_tests_dir_code_file(raw_path, &wrapped) {
    check_test_suite_dir_member(path, diagnostics);
    return Ok(());
  }

  if let Some(owner_stem) = enclosing_test_dir_owner_stem(raw_path) {
    check_colocated_test_suite_dir_file(vfs, path, &owner_stem, diagnostics);
    return Ok(());
  }

  if is_test_case_filename(raw_path) {
    if let Some(expected_prod) = strip_direct_test_suffix(raw_path)
      && vfs.find_file(&expected_prod).is_none()
    {
      diagnostics.push(Diagnostic::error(
        path,
        1,
        "orphan-test",
        format!("Test file '{path}' has no matching source module '{expected_prod}'."),
      ));
    }
    return Ok(());
  }

  if is_test_like_path(raw_path) || config.topology.shell_entrypoints.contains(path) {
    return Ok(());
  }
  if is_executable_prod_file(vfs, path)? && !has_covering_test(vfs, raw_path) {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "colocated-test",
      format!("Executable module '{path}' requires a co-located `<stem>_test` sibling."),
    ));
  }
  Ok(())
}

fn check_testing_dir_file(
  vfs: &RepoVfs,
  path: &RepoPath,
  wrapped: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some((before_testing, after_testing)) = wrapped.split_once("/testing/") else {
    return;
  };
  let before_dir = before_testing.trim_start_matches('/');
  if !before_testing.contains("/tests/")
    && let Some(owner_stem) = owner_stem_from_dir(before_dir)
    && !check_enclosing_test_dir_owner(vfs, path, &owner_stem, diagnostics)
  {
    return;
  }
  if after_testing.contains('/') {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "testing-dir-flat",
      format!(
        "`testing/` directory must remain flat ('{path}'); keep helpers and direct `<noun>_test.*` siblings at `testing/` root (split oversized helpers into finer domain nouns instead of nested subdirectories)."
      ),
    ));
    return;
  }
  if is_test_case_filename(path.as_str())
    && let Some(expected_helper) = strip_direct_test_suffix(path.as_str())
    && vfs.find_file(&expected_helper).is_none()
  {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "orphan-test",
      format!("Test file '{path}' has no matching helper module '{expected_helper}'."),
    ));
  }
}

fn check_testing_router_file(
  vfs: &RepoVfs,
  path: &RepoPath,
  wrapped: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if !wrapped.contains("/tests/")
    && let Some(owner_stem) = enclosing_test_dir_owner_stem(path.as_str())
    && !check_enclosing_test_dir_owner(vfs, path, &owner_stem, diagnostics)
  {
    return Ok(());
  }
  if !has_sibling_rust_testing_member(vfs, path.as_str())
    || !is_pure_rust_testing_router(vfs.read_utf8(path)?)
  {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "test-helper-in-testing-dir",
      format!(
        "Rust `testing.rs` router '{path}' must declare only external `mod`/`use` items backed by a populated sibling `testing/` directory; move helper definitions into `testing/<noun>.rs`."
      ),
    ));
  }
  Ok(())
}

fn is_non_it_tests_dir_code_file(path: &str, wrapped: &str) -> bool {
  wrapped.contains("/tests/")
    && (has_extension(path, "rs") || has_extension(path, "ts") || has_extension(path, "py"))
    && !is_rust_it_test_file(path, wrapped)
}

fn is_rust_it_test_file(path: &str, wrapped: &str) -> bool {
  has_extension(path, "rs")
    && wrapped.split_once("/tests/").is_some_and(|(_, tail)| tail.starts_with("it/"))
}

fn check_colocated_test_suite_dir_file(
  vfs: &RepoVfs,
  path: &RepoPath,
  owner_stem: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if !check_enclosing_test_dir_owner(vfs, path, owner_stem, diagnostics) {
    return;
  }
  let raw_path = path.as_str();
  if has_extension(raw_path, "rs") || has_extension(raw_path, "ts") || has_extension(raw_path, "py")
  {
    check_test_suite_dir_member(path, diagnostics);
  }
}

fn check_enclosing_test_dir_owner(
  vfs: &RepoVfs,
  path: &RepoPath,
  owner_stem: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> bool {
  let Some(expected_prod) = owner_source_path(owner_stem, path) else {
    return true;
  };
  if vfs.find_file(&expected_prod).is_none() {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "orphan-test",
      format!("Test file '{path}' has no matching source module '{expected_prod}'."),
    ));
    return false;
  }
  if let Some(extension) = path.extension() {
    let direct_test = format!("{owner_stem}_test.{extension}");
    if vfs.find_file(&direct_test).is_some() {
      diagnostics.push(Diagnostic::error(
        path,
        1,
        "duplicate-test-layout",
        format!(
          "Split test suite '{path}' cannot coexist with single-file '{direct_test}'; consolidate into `{owner_stem}_test/`."
        ),
      ));
    }
  }
  true
}

fn check_test_suite_dir_member(path: &RepoPath, diagnostics: &mut Vec<Diagnostic>) {
  let raw_path = path.as_str();
  let file_name = path.file_name();
  if matches!(file_name, "__init__.py" | "conftest.py") || is_test_case_filename(raw_path) {
    return;
  }
  diagnostics.push(Diagnostic::error(
    path,
    1,
    "test-helper-in-testing-dir",
    format!(
      "Non-test helper '{path}' inside a test directory must live under a `testing/` subdirectory (or end in `_test.*` if it is a test suite)."
    ),
  ));
}

fn has_sibling_rust_testing_member(vfs: &RepoVfs, path: &str) -> bool {
  let prefix = path
    .rsplit_once('/')
    .map_or_else(|| "testing/".to_owned(), |(parent_dir, _)| format!("{parent_dir}/testing/"));
  vfs.files_with_prefix(&prefix).iter().any(|p| p.has_extension("rs"))
}

fn is_pure_rust_testing_router(source: &str) -> bool {
  let Ok(parsed) = syn::parse_file(source) else {
    return true;
  };
  parsed.items.iter().all(|item| match item {
    Item::Mod(item_mod) => item_mod.content.is_none(),
    Item::Use(_) => true,
    _ => false,
  })
}

fn owner_source_path(owner_stem: &str, path: &RepoPath) -> Option<String> {
  let extension = path.extension()?;
  matches!(extension, "rs" | "ts" | "py").then(|| format!("{owner_stem}.{extension}"))
}

fn strip_direct_test_suffix(path: &str) -> Option<String> {
  for (suffix, extension) in [("_test.rs", ".rs"), ("_test.ts", ".ts"), ("_test.py", ".py")] {
    if let Some(stem) = path.strip_suffix(suffix) {
      return Some(format!("{stem}{extension}"));
    }
  }
  None
}

fn enclosing_test_dir_owner_stem(path: &str) -> Option<String> {
  let parent_dir = path.rsplit_once('/').map(|(dir, _)| dir)?;
  owner_stem_from_dir(parent_dir)
}

fn owner_stem_from_dir(dir: &str) -> Option<String> {
  if dir.is_empty() {
    return None;
  }
  let mut prefix = Vec::new();
  for segment in dir.split('/') {
    if let Some(owner) = segment.strip_suffix("_test")
      && !owner.is_empty()
    {
      return Some(if prefix.is_empty() {
        owner.to_owned()
      } else {
        format!("{}/{owner}", prefix.join("/"))
      });
    }
    prefix.push(segment);
  }
  None
}

fn has_covering_test(vfs: &RepoVfs, path: &str) -> bool {
  let Some((stem_path, extension)) = path.rsplit_once('.') else {
    return true;
  };
  if has_test_file_or_suite_dir(vfs, stem_path, extension) {
    return true;
  }
  if let Some((parent_dir, _)) = stem_path.rsplit_once('/')
    && has_test_file_or_suite_dir(vfs, parent_dir, extension)
  {
    return true;
  }
  false
}

fn has_test_file_or_suite_dir(vfs: &RepoVfs, stem_path: &str, extension: &str) -> bool {
  let direct = format!("{stem_path}_test.{extension}");
  if vfs.find_file(&direct).is_some() {
    return true;
  }
  let dir_prefix = format!("{stem_path}_test/");
  let expected_suffix = format!("_test.{extension}");
  vfs.files_with_prefix(&dir_prefix).iter().any(|p| {
    let raw = p.as_str();
    let tail = &raw[dir_prefix.len()..];
    !tail.starts_with("testing/") && !tail.contains("/testing/") && raw.ends_with(&expected_suffix)
  })
}

fn is_executable_prod_file(vfs: &RepoVfs, path: &RepoPath) -> Result<bool, TarskiError> {
  let raw_path = path.as_str();
  if raw_path.ends_with(".config.ts")
    || raw_path.ends_with(".d.ts")
    || raw_path.ends_with("__init__.py")
    || raw_path.ends_with("__main__.py")
  {
    return Ok(false);
  }
  if has_extension(raw_path, "rs") {
    let content = vfs.read_utf8(path)?;
    return Ok(rust_file_has_executable_code(content));
  }
  if has_extension(raw_path, "ts") {
    let content = vfs.read_utf8(path)?;
    return Ok(ts_file_has_executable_code(raw_path, content));
  }
  if has_extension(raw_path, "py") {
    let content = vfs.read_utf8(path)?;
    return Ok(python_file_has_executable_code(content));
  }
  Ok(false)
}

fn rust_file_has_executable_code(source: &str) -> bool {
  let Ok(parsed) = syn::parse_file(source) else {
    return false;
  };
  for item in &parsed.items {
    if item_is_cfg_test(item) {
      continue;
    }
    match item {
      Item::Fn(_) | Item::Macro(_) => return true,
      Item::Impl(item_impl)
        if item_impl
          .items
          .iter()
          .any(|ii| matches!(ii, ImplItem::Fn(m) if !has_cfg_test_attributes(&m.attrs))) =>
      {
        return true;
      }
      _ => {}
    }
  }
  false
}

fn ts_file_has_executable_code(path: &str, source: &str) -> bool {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path) else {
    return false;
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  parsed.program.body.iter().any(ts_statement_is_executable)
}

fn ts_statement_is_executable(statement: &Statement<'_>) -> bool {
  if let Some(module_declaration) = statement.as_module_declaration() {
    return match module_declaration {
      ModuleDeclaration::ExportDeclaration(exp) => ts_declaration_is_executable(&exp.declaration),
      ModuleDeclaration::ExportDefaultDeclaration(_) => true,
      _ => false,
    };
  }
  if let Some(declaration) = statement.as_declaration() {
    return ts_declaration_is_executable(declaration);
  }
  !matches!(statement, Statement::EmptyStatement(_))
}

fn ts_declaration_is_executable(declaration: &Declaration<'_>) -> bool {
  match declaration {
    Declaration::FunctionDeclaration(f) => f.body.is_some(),
    Declaration::ClassDeclaration(c) => c.body.body.iter().any(
      |element| matches!(element, ClassElement::MethodDefinition(m) if m.value.body.is_some()),
    ),
    Declaration::VariableDeclaration(v) => v.declarations.iter().any(|d| {
      d.init.as_ref().is_some_and(|init| {
        matches!(
          init,
          Expression::ArrowFunctionExpression(_)
            | Expression::FunctionExpression(_)
            | Expression::ObjectExpression(_)
            | Expression::CallExpression(_)
            | Expression::NewExpression(_)
        )
      })
    }),
    _ => false,
  }
}

fn check_single_prod_tsconfig(
  vfs: &RepoVfs,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let cleaned = strip_jsonc_comments(vfs.read_utf8(path)?);
  let value: serde_json::Value = serde_json::from_str(&cleaned)
    .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
  let raw_includes = extract_json_string_array(&value, "include");
  let includes: Vec<&str> = if raw_includes.is_empty() { vec!["**/*"] } else { raw_includes };
  let excludes = extract_json_string_array(&value, "exclude");

  if excludes.is_empty() {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      RULE_PROD_TEST_EXCLUSION,
      format!("`{path}` must declare a non-empty `exclude` array covering UI test files."),
    ));
    return Ok(());
  }

  let owner_prefix = tsconfig_owner_prefix(path);
  if let Some(leaked) = find_leaked_ts_test(vfs, &owner_prefix, &includes, &excludes) {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      RULE_PROD_TEST_EXCLUSION,
      format!("`{path}` `exclude` does not exclude UI test module '{leaked}'."),
    ));
  }
  Ok(())
}

fn extract_json_string_array<'a>(value: &'a serde_json::Value, key: &str) -> Vec<&'a str> {
  value
    .get(key)
    .and_then(serde_json::Value::as_array)
    .map_or_else(Vec::new, |array| array.iter().filter_map(serde_json::Value::as_str).collect())
}

fn tsconfig_owner_prefix(tsconfig_path: &RepoPath) -> String {
  let parent = tsconfig_path.parent_dir();
  if parent.is_empty() { String::new() } else { format!("{parent}/") }
}

fn collect_included_ts_tests(vfs: &RepoVfs, owner_prefix: &str, includes: &[&str]) -> Vec<String> {
  let norm_prefix = normalize_relative_path(owner_prefix);
  let mut out = Vec::new();
  for path in vfs.files_with_prefix(&norm_prefix) {
    let raw_path = path.as_str();
    let maybe_local = if norm_prefix.is_empty() {
      Some(raw_path)
    } else {
      raw_path.strip_prefix(norm_prefix.as_str())
    };
    if let Some(local_path) = maybe_local
      && has_extension(raw_path, "ts")
      && is_test_like_path(raw_path)
      && matches_any_ts_glob(includes, local_path)
    {
      out.push(local_path.to_owned());
    }
  }
  out
}

fn synthesize_ts_test_probes(includes: &[&str]) -> Vec<String> {
  let mut probes = BTreeSet::new();
  for &include in includes {
    let base = include_base_dir(include);
    let base_prefix = if base.is_empty() { String::new() } else { format!("{base}/") };
    for prefix in [base_prefix.as_str(), &format!("{base_prefix}nested/")] {
      for suffix in ["probe_test.ts", "testing/probe.ts", "probe_test/part_test.ts"] {
        let candidate = format!("{prefix}{suffix}");
        if matches_any_ts_glob(includes, &candidate) {
          probes.insert(candidate);
        }
      }
    }
    if base.is_empty() {
      for candidate in ["tests/probe/probe_test.ts", "tests/probe/testing/probe.ts"] {
        if matches_any_ts_glob(includes, candidate) {
          probes.insert(candidate.to_owned());
        }
      }
    }
  }
  probes.into_iter().collect()
}

fn include_base_dir(pattern: &str) -> String {
  let trimmed = pattern.trim_start_matches("./").trim_matches('/');
  let fixed: Vec<&str> = trimmed
    .split('/')
    .take_while(|segment| !segment.contains('*') && !segment.contains('?'))
    .collect();
  fixed.join("/")
}

fn matches_any_ts_glob(patterns: &[&str], local_path: &str) -> bool {
  patterns.iter().any(|pattern| matches_ts_glob(pattern, local_path))
}

#[cfg(test)]
#[path = "test_layout_test.rs"]
mod tests;
