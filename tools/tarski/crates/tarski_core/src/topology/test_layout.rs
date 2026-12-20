//! Co-located `<stem>_test` sibling, single integration-test root, and `tsconfig` exclusion gates.

use std::collections::BTreeSet;
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{ClassElement, Declaration, Expression, ModuleDeclaration, Statement};
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;
use syn::{ImplItem, Item};

use super::toml_scan::{
  find_toml_key_array_span,
  scan_toml_array_string_tokens,
  scan_toml_single_section_ranges,
};
use crate::config::{
  DEFAULT_CONFIG_NAME,
  Stratum,
  TarskiConfig,
  classify_stratum,
  glob_matches,
  has_ext,
  is_standalone_test_path,
  line_number_at_offset,
  strip_jsonc_comments,
};
use crate::diagnostics::{Diagnostic, LintError, normalize_rel_path};
use crate::lang::python_file_has_executable_code;
use crate::rules::text_fix::LineIndex;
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
  if !cfg.general.project_manifest_path.is_empty()
    && file_set.contains(cfg.general.project_manifest_path.as_str())
  {
    check_manifest_shell_entrypoints(
      vfs,
      file_set,
      &cfg.general.project_manifest_path,
      "topology",
      diags,
    )?;
  }
  if file_set.contains(DEFAULT_CONFIG_NAME) {
    check_manifest_shell_entrypoints(
      vfs,
      file_set,
      DEFAULT_CONFIG_NAME,
      "framework_topology",
      diags,
    )?;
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
  if !cfg.general.project_manifest_path.is_empty() && rel == cfg.general.project_manifest_path {
    check_manifest_shell_entrypoints(vfs, file_set, rel, "topology", diags)?;
  }
  if rel == DEFAULT_CONFIG_NAME {
    check_manifest_shell_entrypoints(vfs, file_set, rel, "framework_topology", diags)?;
  }
  if cfg.topology.production_tsconfigs.iter().any(|p| p == rel) {
    check_single_prod_tsconfig(vfs, rel, file_set, diags)?;
  }
  Ok(())
}

fn check_single_colocated_or_it_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if classify_stratum(&cfg.targets, rel) == Some(Stratum::S1)
    && rel.contains("/tests/")
    && has_ext(rel, "rs")
  {
    let after_tests = rel.split_once("/tests/").map_or("", |(_, tail)| tail);
    if after_tests != "it/main.rs" && !after_tests.starts_with("it/") {
      diags.push(Diagnostic::error(
        rel,
        1,
        "single-it-root",
        "S1 Rust integration tests under `*/tests/` must consolidate into `tests/it/main.rs`.",
      ));
    }
    return Ok(());
  }

  if is_unit_test_sibling_path(rel) {
    if !is_standalone_test_path(&cfg.targets, rel)
      && let Some(expected_prod) = expected_prod_path_for_test(rel)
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

fn check_manifest_shell_entrypoints(
  vfs: &RepoVfs,
  file_set: &BTreeSet<&str>,
  manifest_rel: &str,
  section_name: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let raw = vfs.read_utf8(manifest_rel)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: manifest_rel.to_owned(), message: err.to_string() })?;
  let Some(arr) = parsed
    .get(section_name)
    .and_then(|sec| sec.get("shell_entrypoints"))
    .and_then(toml::Value::as_array)
  else {
    return Ok(());
  };
  if arr.is_empty() {
    return Ok(());
  }

  let lines = LineIndex::new(raw);
  let section_ranges = scan_toml_single_section_ranges(raw, &lines);
  let array_span = section_ranges.get(section_name).and_then(|&(start, end)| {
    find_toml_key_array_span(raw, &lines, (start + 1, end), "shell_entrypoints")
  });
  let tokens = array_span.map_or_else(Vec::new, |span| scan_toml_array_string_tokens(raw, span));

  for (idx, item) in arr.iter().enumerate() {
    let Some(raw_entry) = item.as_str() else {
      continue;
    };
    let entry = normalize_rel_path(raw_entry);
    let Some(reason) = stale_shell_entrypoint_reason(vfs, file_set, &entry)? else {
      continue;
    };
    let span = (tokens.len() == arr.len()).then(|| tokens[idx]);
    let line = span.map_or(1, |sp| line_number_at_offset(raw, sp.start()));
    let mut diag = Diagnostic::error(
      manifest_rel,
      line,
      "stale-shell-entrypoint",
      format!(
        "Stale `shell_entrypoints` entry '{entry}' {reason}; remove it from `{manifest_rel}`."
      ),
    );
    if let Some(sp) = span {
      diag = diag.with_span(sp);
    }
    diags.push(diag);
  }
  Ok(())
}

fn stale_shell_entrypoint_reason(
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

fn is_unit_test_sibling_path(rel: &str) -> bool {
  if rel.contains("/tests/") {
    return false;
  }
  enclosing_test_dir_owner_stem(rel).is_some()
    || rel.ends_with("_test.rs")
    || rel.ends_with("_test.ts")
    || rel.ends_with("_test.py")
    || rel.ends_with(".test.ts")
}

fn expected_prod_path_for_test(rel: &str) -> Option<String> {
  if let Some(owner_stem) = enclosing_test_dir_owner_stem(rel) {
    let ext = Path::new(rel).extension().and_then(|e| e.to_str())?;
    if matches!(ext, "rs" | "ts" | "py") {
      return Some(format!("{owner_stem}.{ext}"));
    }
    return None;
  }
  for (suffix, ext) in
    [("_test.rs", ".rs"), ("_test.ts", ".ts"), (".test.ts", ".ts"), ("_test.py", ".py")]
  {
    if let Some(stem) = rel.strip_suffix(suffix) {
      return Some(format!("{stem}{ext}"));
    }
  }
  None
}

fn enclosing_test_dir_owner_stem(rel: &str) -> Option<String> {
  let parent_dir = rel.rsplit_once('/').map(|(dir, _)| dir)?;
  let mut prefix = Vec::new();
  for seg in parent_dir.split('/') {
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
  file_set.range(dir_prefix.as_str()..).take_while(|p| p.starts_with(&dir_prefix)).any(
    |p| match ext {
      "ts" => p.ends_with("_test.ts") || p.ends_with(".test.ts"),
      "py" => p.ends_with("_test.py"),
      _ => has_ext(p, ext),
    },
  )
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
  let mut targets = collect_included_ui_tests(file_set, &owner_prefix, &includes);
  targets.extend(synthesize_tsconfig_test_probes(&includes));

  if let Some(leaked) =
    targets.iter().find(|candidate| !matches_any_tsconfig_glob(&excludes, candidate))
  {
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

fn collect_included_ui_tests(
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
      && matches_any_tsconfig_glob(includes, local_rel)
    {
      out.push(local_rel.to_owned());
    }
  }
  out
}

fn synthesize_tsconfig_test_probes(includes: &[&str]) -> Vec<String> {
  let mut probes = BTreeSet::new();
  for &inc in includes {
    let base = include_base_dir(inc);
    let prefix = if base.is_empty() { "src".to_owned() } else { base };
    for suffix in ["probe_test.ts", "probe.test.ts", "probe_test_support.ts", "probe_test/part.ts"]
    {
      let candidate = format!("{prefix}/{suffix}");
      if matches_any_tsconfig_glob(includes, &candidate) {
        probes.insert(candidate);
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

fn matches_any_tsconfig_glob(patterns: &[&str], local_rel: &str) -> bool {
  patterns.iter().any(|pat| matches_tsconfig_glob(pat, local_rel))
}

fn matches_tsconfig_glob(pattern: &str, local_rel: &str) -> bool {
  let clean = pattern.trim_start_matches("./").trim_end_matches('/');
  if glob_matches(clean, local_rel) {
    return true;
  }
  if !clean.contains('*') && !clean.contains('?') {
    return glob_matches(&format!("{clean}/**"), local_rel);
  }
  false
}

#[cfg(test)]
#[path = "test_layout_test.rs"]
mod tests;
