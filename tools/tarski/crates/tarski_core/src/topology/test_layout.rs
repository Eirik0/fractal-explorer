//! Co-located `<stem>_test` sibling, single integration-test root, and `tsconfig` exclusion gates.

use std::collections::BTreeSet;
use std::path::Path;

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
  has_ext,
  strip_jsonc_comments,
};
use crate::diagnostics::{Diagnostic, LintError, normalize_rel_path};
use crate::lang::python_file_has_executable_code;
use crate::rules::comments::is_test_case_filename;
use crate::rules::{has_cfg_test_attrs, is_test_like_path, item_is_cfg_test};
use crate::vfs::RepoVfs;

pub(super) fn check_colocated_tests_and_it_roots(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  for rel in vfs.files() {
    check_single_colocated_or_it_file(vfs, cfg, file_set, rel, diags)?;
  }
  Ok(())
}

pub(super) fn check_prod_tsconfig_test_exclusions(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  for rel in &cfg.topology.production_tsconfigs {
    if file_set.contains(rel.as_str()) {
      check_single_prod_tsconfig(vfs, rel, file_set, diags)?;
    }
  }
  Ok(())
}

pub(super) fn check_test_layout_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  check_single_colocated_or_it_file(vfs, cfg, file_set, rel, diags)?;
  if cfg.topology.production_tsconfigs.iter().any(|p| p == rel) {
    check_single_prod_tsconfig(vfs, rel, file_set, diags)?;
  }
  Ok(())
}

pub(super) fn stale_shell_entrypoint_reason(
  vfs: &RepoVfs,
  file_set: &BTreeSet<&str>,
  entry: &str,
) -> Result<Option<&'static str>, LintError> {
  if !file_set.contains(entry) {
    return Ok(Some("does not exist in the repository"));
  }
  if is_test_like_path(entry) {
    return Ok(Some("is already a test path"));
  }
  if !is_executable_prod_file(vfs, entry)? {
    return Ok(Some("contains no executable production code"));
  }
  if has_covering_test(entry, file_set) {
    return Ok(Some("already has a covering test"));
  }
  Ok(None)
}

pub(super) fn find_leaked_ts_test(
  file_set: &BTreeSet<&str>,
  owner_prefix: &str,
  includes: &[&str],
  excludes: &[&str],
) -> Option<String> {
  let mut targets = collect_included_ts_tests(file_set, owner_prefix, includes);
  targets.extend(synthesize_ts_test_probes(includes));
  targets.into_iter().find(|candidate| !matches_any_ts_glob(excludes, candidate))
}

pub(super) fn matches_ts_glob(pattern: &str, local_rel: &str) -> bool {
  let clean = pattern.trim_start_matches("./").trim_end_matches('/');
  if glob_matches(clean, local_rel) {
    return true;
  }
  if !clean.contains('*') && !clean.contains('?') {
    return glob_matches(&format!("{clean}/**"), local_rel);
  }
  false
}

fn check_single_colocated_or_it_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let wrapped = format!("/{rel}");
  if classify_stratum(&cfg.targets, rel) == Some(Stratum::S1)
    && wrapped.contains("/tests/")
    && has_ext(rel, "rs")
  {
    let after_tests = wrapped.split_once("/tests/").map_or("", |(_, tail)| tail);
    if !after_tests.starts_with("it/") {
      diags.push(Diagnostic::error(
        rel,
        1,
        "single-it-root",
        "S1 Rust integration tests under `*/tests/` must consolidate into `tests/it/main.rs`.",
      ));
      return Ok(());
    }
  }

  if wrapped.contains("/testing/") {
    check_testing_dir_file(rel, &wrapped, file_set, diags);
    return Ok(());
  }

  if wrapped.ends_with("/testing.rs") {
    check_testing_router_file(vfs, rel, &wrapped, file_set, diags)?;
    return Ok(());
  }

  if is_rust_it_test_file(rel, &wrapped) {
    return Ok(());
  }

  if is_non_it_tests_dir_code_file(rel, &wrapped) {
    check_test_suite_dir_member(rel, diags);
    return Ok(());
  }

  if let Some(owner_stem) = enclosing_test_dir_owner_stem(rel) {
    check_colocated_test_suite_dir_file(rel, &owner_stem, file_set, diags);
    return Ok(());
  }

  if is_test_case_filename(rel) {
    if let Some(expected_prod) = strip_direct_test_suffix(rel)
      && !file_set.contains(expected_prod.as_str())
    {
      diags.push(Diagnostic::error(
        rel,
        1,
        "orphan-test",
        format!("Test file '{rel}' has no matching source module '{expected_prod}'."),
      ));
    }
    return Ok(());
  }

  if is_test_like_path(rel) || cfg.topology.shell_entrypoints.contains(rel) {
    return Ok(());
  }
  if is_executable_prod_file(vfs, rel)? && !has_covering_test(rel, file_set) {
    diags.push(Diagnostic::error(
      rel,
      1,
      "colocated-test",
      format!("Executable module '{rel}' requires a co-located `<stem>_test` sibling."),
    ));
  }
  Ok(())
}

fn check_testing_dir_file(
  rel: &str,
  wrapped: &str,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) {
  let Some((before_testing, after_testing)) = wrapped.split_once("/testing/") else {
    return;
  };
  let before_dir = before_testing.trim_start_matches('/');
  if !before_testing.contains("/tests/")
    && let Some(owner_stem) = owner_stem_from_dir(before_dir)
    && !check_enclosing_test_dir_owner(rel, &owner_stem, file_set, diags)
  {
    return;
  }
  if after_testing.contains('/') {
    diags.push(Diagnostic::error(
      rel,
      1,
      "testing-dir-flat",
      format!(
        "`testing/` directory must remain flat ('{rel}'); keep helpers and direct `<noun>_test.*` siblings at `testing/` root (split oversized helpers into finer domain nouns instead of nested subdirectories)."
      ),
    ));
    return;
  }
  if is_test_case_filename(rel)
    && let Some(expected_helper) = strip_direct_test_suffix(rel)
    && !file_set.contains(expected_helper.as_str())
  {
    diags.push(Diagnostic::error(
      rel,
      1,
      "orphan-test",
      format!("Test file '{rel}' has no matching helper module '{expected_helper}'."),
    ));
  }
}

fn check_testing_router_file(
  vfs: &RepoVfs,
  rel: &str,
  wrapped: &str,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !wrapped.contains("/tests/")
    && let Some(owner_stem) = enclosing_test_dir_owner_stem(rel)
    && !check_enclosing_test_dir_owner(rel, &owner_stem, file_set, diags)
  {
    return Ok(());
  }
  if !has_sibling_rust_testing_member(rel, file_set)
    || !is_pure_rust_testing_router(vfs.read_utf8(rel)?)
  {
    diags.push(Diagnostic::error(
      rel,
      1,
      "test-helper-in-testing-dir",
      format!(
        "Rust `testing.rs` router '{rel}' must declare only external `mod`/`use` items backed by a populated sibling `testing/` directory; move helper definitions into `testing/<noun>.rs`."
      ),
    ));
  }
  Ok(())
}

fn is_non_it_tests_dir_code_file(rel: &str, wrapped: &str) -> bool {
  wrapped.contains("/tests/")
    && (has_ext(rel, "rs") || has_ext(rel, "ts") || has_ext(rel, "py"))
    && !is_rust_it_test_file(rel, wrapped)
}

fn is_rust_it_test_file(rel: &str, wrapped: &str) -> bool {
  has_ext(rel, "rs")
    && wrapped.split_once("/tests/").is_some_and(|(_, tail)| tail.starts_with("it/"))
}

fn check_colocated_test_suite_dir_file(
  rel: &str,
  owner_stem: &str,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) {
  if !check_enclosing_test_dir_owner(rel, owner_stem, file_set, diags) {
    return;
  }
  if has_ext(rel, "rs") || has_ext(rel, "ts") || has_ext(rel, "py") {
    check_test_suite_dir_member(rel, diags);
  }
}

fn check_enclosing_test_dir_owner(
  rel: &str,
  owner_stem: &str,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> bool {
  let Some(expected_prod) = owner_source_path(owner_stem, rel) else {
    return true;
  };
  if !file_set.contains(expected_prod.as_str()) {
    diags.push(Diagnostic::error(
      rel,
      1,
      "orphan-test",
      format!("Test file '{rel}' has no matching source module '{expected_prod}'."),
    ));
    return false;
  }
  if let Some(ext) = Path::new(rel).extension().and_then(|e| e.to_str()) {
    let direct_test = format!("{owner_stem}_test.{ext}");
    if file_set.contains(direct_test.as_str()) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "duplicate-test-layout",
        format!(
          "Split test suite '{rel}' cannot coexist with single-file '{direct_test}'; consolidate into `{owner_stem}_test/`."
        ),
      ));
    }
  }
  true
}

fn check_test_suite_dir_member(rel: &str, diags: &mut Vec<Diagnostic>) {
  let file_name = Path::new(rel).file_name().and_then(|n| n.to_str()).unwrap_or_default();
  if matches!(file_name, "__init__.py" | "conftest.py") || is_test_case_filename(rel) {
    return;
  }
  diags.push(Diagnostic::error(
    rel,
    1,
    "test-helper-in-testing-dir",
    format!(
      "Non-test helper '{rel}' inside a test directory must live under a `testing/` subdirectory (or end in `_test.*` if it is a test suite)."
    ),
  ));
}

fn has_sibling_rust_testing_member(rel: &str, file_set: &BTreeSet<&str>) -> bool {
  let prefix = rel
    .rsplit_once('/')
    .map_or_else(|| "testing/".to_owned(), |(parent_dir, _)| format!("{parent_dir}/testing/"));
  file_set.range(prefix.as_str()..).take_while(|p| p.starts_with(&prefix)).any(|p| has_ext(p, "rs"))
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

fn owner_source_path(owner_stem: &str, rel: &str) -> Option<String> {
  let ext = Path::new(rel).extension().and_then(|e| e.to_str())?;
  matches!(ext, "rs" | "ts" | "py").then(|| format!("{owner_stem}.{ext}"))
}

fn strip_direct_test_suffix(rel: &str) -> Option<String> {
  for (suffix, ext) in [("_test.rs", ".rs"), ("_test.ts", ".ts"), ("_test.py", ".py")] {
    if let Some(stem) = rel.strip_suffix(suffix) {
      return Some(format!("{stem}{ext}"));
    }
  }
  None
}

fn enclosing_test_dir_owner_stem(rel: &str) -> Option<String> {
  let parent_dir = rel.rsplit_once('/').map(|(dir, _)| dir)?;
  owner_stem_from_dir(parent_dir)
}

fn owner_stem_from_dir(dir: &str) -> Option<String> {
  if dir.is_empty() {
    return None;
  }
  let mut prefix = Vec::new();
  for seg in dir.split('/') {
    if let Some(owner) = seg.strip_suffix("_test")
      && !owner.is_empty()
    {
      return Some(if prefix.is_empty() {
        owner.to_owned()
      } else {
        format!("{}/{owner}", prefix.join("/"))
      });
    }
    prefix.push(seg);
  }
  None
}

fn has_covering_test(rel: &str, file_set: &BTreeSet<&str>) -> bool {
  let Some((stem_path, ext)) = rel.rsplit_once('.') else {
    return true;
  };
  if has_test_file_or_suite_dir(stem_path, ext, file_set) {
    return true;
  }
  if let Some((parent_dir, _)) = stem_path.rsplit_once('/')
    && has_test_file_or_suite_dir(parent_dir, ext, file_set)
  {
    return true;
  }
  false
}

fn has_test_file_or_suite_dir(stem_path: &str, ext: &str, file_set: &BTreeSet<&str>) -> bool {
  let direct = format!("{stem_path}_test.{ext}");
  if file_set.contains(direct.as_str()) {
    return true;
  }
  let dir_prefix = format!("{stem_path}_test/");
  let expected_suffix = format!("_test.{ext}");
  file_set.range(dir_prefix.as_str()..).take_while(|p| p.starts_with(&dir_prefix)).any(|p| {
    let tail = &p[dir_prefix.len()..];
    !tail.starts_with("testing/") && !tail.contains("/testing/") && p.ends_with(&expected_suffix)
  })
}

fn is_executable_prod_file(vfs: &RepoVfs, rel: &str) -> Result<bool, LintError> {
  if rel.ends_with(".config.ts")
    || rel.ends_with(".d.ts")
    || rel.ends_with("__init__.py")
    || rel.ends_with("__main__.py")
  {
    return Ok(false);
  }
  if has_ext(rel, "rs") {
    let content = vfs.read_utf8(rel)?;
    return Ok(rust_file_has_executable_code(content));
  }
  if has_ext(rel, "ts") {
    let content = vfs.read_utf8(rel)?;
    return Ok(ts_file_has_executable_code(rel, content));
  }
  if has_ext(rel, "py") {
    let content = vfs.read_utf8(rel)?;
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
      Item::Impl(imp)
        if imp
          .items
          .iter()
          .any(|ii| matches!(ii, ImplItem::Fn(m) if !has_cfg_test_attrs(&m.attrs))) =>
      {
        return true;
      }
      _ => {}
    }
  }
  false
}

fn ts_file_has_executable_code(rel: &str, source: &str) -> bool {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel) else {
    return false;
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  parsed.program.body.iter().any(ts_stmt_is_executable)
}

fn ts_stmt_is_executable(stmt: &Statement<'_>) -> bool {
  if let Some(mod_decl) = stmt.as_module_declaration() {
    return match mod_decl {
      ModuleDeclaration::ExportDeclaration(exp) => ts_decl_is_executable(&exp.declaration),
      ModuleDeclaration::ExportDefaultDeclaration(_) => true,
      _ => false,
    };
  }
  if let Some(decl) = stmt.as_declaration() {
    return ts_decl_is_executable(decl);
  }
  !matches!(stmt, Statement::EmptyStatement(_))
}

fn ts_decl_is_executable(decl: &Declaration<'_>) -> bool {
  match decl {
    Declaration::FunctionDeclaration(f) => f.body.is_some(),
    Declaration::ClassDeclaration(c) => c
      .body
      .body
      .iter()
      .any(|el| matches!(el, ClassElement::MethodDefinition(m) if m.value.body.is_some())),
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
  rel: &str,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let cleaned = strip_jsonc_comments(vfs.read_utf8(rel)?);
  let val: serde_json::Value = serde_json::from_str(&cleaned)
    .map_err(|err| LintError::Parse { path: rel.to_owned(), message: err.to_string() })?;
  let raw_includes = extract_json_string_array(&val, "include");
  let includes: Vec<&str> = if raw_includes.is_empty() { vec!["**/*"] } else { raw_includes };
  let excludes = extract_json_string_array(&val, "exclude");

  if excludes.is_empty() {
    diags.push(Diagnostic::error(
      rel,
      1,
      "prod-test-exclusion",
      format!("`{rel}` must declare a non-empty `exclude` array covering UI test files."),
    ));
    return Ok(());
  }

  let owner_prefix = tsconfig_owner_prefix(rel);
  if let Some(leaked) = find_leaked_ts_test(file_set, &owner_prefix, &includes, &excludes) {
    diags.push(Diagnostic::error(
      rel,
      1,
      "prod-test-exclusion",
      format!("`{rel}` `exclude` does not exclude UI test module '{leaked}'."),
    ));
  }
  Ok(())
}

fn extract_json_string_array<'a>(val: &'a serde_json::Value, key: &str) -> Vec<&'a str> {
  val
    .get(key)
    .and_then(serde_json::Value::as_array)
    .map_or_else(Vec::new, |arr| arr.iter().filter_map(serde_json::Value::as_str).collect())
}

fn tsconfig_owner_prefix(tsconfig_rel: &str) -> String {
  Path::new(tsconfig_rel).parent().map_or_else(String::new, |parent| {
    let norm = normalize_rel_path(&parent.to_string_lossy());
    if norm.is_empty() { String::new() } else { format!("{norm}/") }
  })
}

fn collect_included_ts_tests(
  file_set: &BTreeSet<&str>,
  owner_prefix: &str,
  includes: &[&str],
) -> Vec<String> {
  let mut out = Vec::new();
  for &path in file_set {
    let maybe_local =
      if owner_prefix.is_empty() { Some(path) } else { path.strip_prefix(owner_prefix) };
    if let Some(local_rel) = maybe_local
      && has_ext(path, "ts")
      && is_test_like_path(path)
      && matches_any_ts_glob(includes, local_rel)
    {
      out.push(local_rel.to_owned());
    }
  }
  out
}

fn synthesize_ts_test_probes(includes: &[&str]) -> Vec<String> {
  let mut probes = BTreeSet::new();
  for &inc in includes {
    let base = include_base_dir(inc);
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
  let fixed: Vec<&str> =
    trimmed.split('/').take_while(|seg| !seg.contains('*') && !seg.contains('?')).collect();
  fixed.join("/")
}

fn matches_any_ts_glob(patterns: &[&str], local_rel: &str) -> bool {
  patterns.iter().any(|pat| matches_ts_glob(pat, local_rel))
}

#[cfg(test)]
#[path = "test_layout_test.rs"]
mod tests;
