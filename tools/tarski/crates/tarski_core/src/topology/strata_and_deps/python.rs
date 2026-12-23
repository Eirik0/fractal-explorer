//! Python 3.15 AST module indexing, cross-stratum import isolation (`stratum-isolation`),
//! Target-DAG import resolution, and static VFS import-pair extraction.

use std::collections::{BTreeMap, BTreeSet};

use ruff_python_ast::visitor::{Visitor, walk_stmt};
use ruff_python_ast::{Stmt, StmtImport, StmtImportFrom};

use crate::config::{Stratum, TargetSpec, classify_stratum, line_number_at_offset};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};
use crate::lang::parse_python_315;
use crate::tarjan::insert_undirected_pair;
use crate::vfs::RepoVfs;

pub(super) const RULE_STRATUM_ISOLATION: &str = "stratum-isolation";

pub(crate) struct ResolvedPythonImport<'a> {
  pub(crate) target_path: &'a RepoPath,
  pub(crate) line: usize,
  pub(crate) span: ByteSpan,
}

pub(super) struct PythonStratumIndex<'a> {
  targets: &'a [TargetSpec],
  module_to_file: BTreeMap<String, &'a RepoPath>,
  s2_roots: BTreeSet<String>,
}

impl<'a> PythonStratumIndex<'a> {
  pub(super) fn new(all_files: &'a [RepoPath], targets: &'a [TargetSpec]) -> Self {
    let py_files: Vec<&'a RepoPath> =
      all_files.iter().filter(|path| path.has_extension("py")).collect();
    let module_to_file = build_python_module_index(&py_files);
    let mut s2_roots = BTreeSet::new();
    for path in &py_files {
      if classify_stratum(targets, path.as_str()) != Some(Stratum::S2) {
        continue;
      }
      if let Some(root) = extract_s2_root_name(path)
        && !root.is_empty()
      {
        s2_roots.insert(root.to_owned());
      }
    }
    Self { targets, module_to_file, s2_roots }
  }

  pub(super) fn check_file(
    &self,
    path: &RepoPath,
    from_stratum: Stratum,
    source: &str,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    if !source.contains("import") || source.contains('\0') {
      return;
    }
    let parsed = parse_python_315(source);
    let mut visitor = PythonStratumVisitor { path, from_stratum, source, index: self, diagnostics };
    for statement in &parsed.syntax().body {
      visitor.visit_stmt(statement);
    }
  }
}

pub(super) fn collect_python_import_pairs(
  vfs: &RepoVfs,
  pairs: &mut BTreeSet<(RepoPath, RepoPath)>,
) {
  let py_files: Vec<&RepoPath> =
    vfs.files().iter().filter(|path| path.has_extension("py")).collect();
  if py_files.is_empty() {
    return;
  }
  let module_to_file = build_python_module_index(&py_files);
  for path in py_files {
    if let Ok(source) = vfs.read_utf8(path) {
      for resolved in resolve_python_file_imports(path.as_str(), source, &module_to_file) {
        insert_undirected_pair(pairs, path, resolved.target_path);
      }
    }
  }
}

pub(crate) fn build_python_module_index<'a>(
  py_files: &[&'a RepoPath],
) -> BTreeMap<String, &'a RepoPath> {
  let mut index = BTreeMap::new();
  for &path in py_files {
    let raw_path = path.as_str();
    let without_py = raw_path.strip_suffix(".py").unwrap_or(raw_path);
    if without_py != "__init__" {
      let module_path = without_py.strip_suffix("/__init__").unwrap_or(without_py);
      index.insert(module_path.replace('/', "."), path);
    }
    if let Some((_, after_scripts)) = without_py.rsplit_once("/scripts/")
      && after_scripts != "__init__"
    {
      let script_mod =
        after_scripts.strip_suffix("/__init__").unwrap_or(after_scripts).replace('/', ".");
      index.entry(script_mod).or_insert(path);
    }
  }
  index
}

pub(crate) fn resolve_python_file_imports<'a>(
  path: &str,
  source: &str,
  module_to_file: &BTreeMap<String, &'a RepoPath>,
) -> Vec<ResolvedPythonImport<'a>> {
  if !source.contains("import") || source.contains('\0') {
    return Vec::new();
  }
  let parsed = parse_python_315(source);
  let mut collector = PythonImportCollector { path, source, module_to_file, resolved: Vec::new() };
  for statement in &parsed.syntax().body {
    collector.visit_stmt(statement);
  }
  collector.resolved
}

struct PythonImportCollector<'a, 'b> {
  path: &'a str,
  source: &'a str,
  module_to_file: &'a BTreeMap<String, &'b RepoPath>,
  resolved: Vec<ResolvedPythonImport<'b>>,
}

impl<'a> Visitor<'a> for PythonImportCollector<'_, '_> {
  fn visit_stmt(&mut self, statement: &'a Stmt) {
    match statement {
      Stmt::Import(import_statement) => {
        for alias in &import_statement.names {
          if let Some(target_path) = lookup_module_file(alias.name.as_str(), self.module_to_file) {
            let span = range_to_span(alias.name.range, self.source.len());
            let line = line_number_at_offset(self.source, span.start());
            self.resolved.push(ResolvedPythonImport { target_path, line, span });
          }
        }
      }
      Stmt::ImportFrom(import_from) => {
        let Some(base_module) = resolve_from_base_module(self.path, import_from) else {
          walk_stmt(self, statement);
          return;
        };
        let span = range_to_span(import_from.range, self.source.len());
        let line = line_number_at_offset(self.source, span.start());
        for alias in &import_from.names {
          let alias_name = alias.name.as_str();
          let candidate = if alias_name == "*" || base_module.is_empty() {
            if alias_name == "*" { base_module.clone() } else { alias_name.to_owned() }
          } else {
            format!("{base_module}.{alias_name}")
          };
          if !candidate.is_empty()
            && let Some(target_path) = lookup_module_file(&candidate, self.module_to_file)
          {
            self.resolved.push(ResolvedPythonImport { target_path, line, span });
          }
        }
      }
      _ => {}
    }
    walk_stmt(self, statement);
  }
}

struct PythonStratumVisitor<'a, 'b> {
  path: &'a RepoPath,
  from_stratum: Stratum,
  source: &'a str,
  index: &'a PythonStratumIndex<'b>,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Visitor<'a> for PythonStratumVisitor<'_, '_> {
  fn visit_stmt(&mut self, statement: &'a Stmt) {
    match statement {
      Stmt::Import(import_statement) => self.check_import(import_statement),
      Stmt::ImportFrom(import_from) => self.check_import_from(import_from),
      _ => {}
    }
    walk_stmt(self, statement);
  }
}

impl PythonStratumVisitor<'_, '_> {
  fn check_import(&mut self, import_statement: &StmtImport) {
    for alias in &import_statement.names {
      let mod_name = alias.name.as_str();
      let span = range_to_span(alias.name.range, self.source.len());
      let line = line_number_at_offset(self.source, span.start());
      if let Some((target_path, to_stratum)) = self.resolve_module_stratum(mod_name) {
        if to_stratum != self.from_stratum {
          self.diagnostics.push(
            Diagnostic::error(
              self.path,
              line,
              RULE_STRATUM_ISOLATION,
              format!(
                "Stratum {:?} Python module '{}' cannot import {:?} module '{target_path}'.",
                self.from_stratum, self.path, to_stratum
              ),
            )
            .with_span(span),
          );
        }
      } else if self.from_stratum == Stratum::S0 {
        let root = mod_name.split('.').next().unwrap_or("");
        if self.index.s2_roots.contains(root) {
          self.diagnostics.push(
            Diagnostic::error(
              self.path,
              line,
              RULE_STRATUM_ISOLATION,
              format!(
                "Stratum S0 Python module '{}' cannot import Stratum S2 module '{mod_name}'.",
                self.path
              ),
            )
            .with_span(span),
          );
        }
      }
    }
  }

  fn check_import_from(&mut self, import_from: &StmtImportFrom) {
    let span = range_to_span(import_from.range, self.source.len());
    let line = line_number_at_offset(self.source, span.start());
    let Some(base_module) = resolve_from_base_module(self.path.as_str(), import_from) else {
      return;
    };

    let mut resolved_any = false;
    for alias in &import_from.names {
      let alias_name = alias.name.as_str();
      let candidate = if alias_name == "*" || base_module.is_empty() {
        if alias_name == "*" { base_module.clone() } else { alias_name.to_owned() }
      } else {
        format!("{base_module}.{alias_name}")
      };
      if !candidate.is_empty()
        && let Some((target_path, to_stratum)) = self.resolve_module_stratum(&candidate)
      {
        resolved_any = true;
        if to_stratum != self.from_stratum {
          self.diagnostics.push(
            Diagnostic::error(
              self.path,
              line,
              RULE_STRATUM_ISOLATION,
              format!(
                "Stratum {:?} Python module '{}' cannot import {:?} module '{target_path}'.",
                self.from_stratum, self.path, to_stratum
              ),
            )
            .with_span(span),
          );
          return;
        }
      }
    }
    if resolved_any {
      return;
    }

    if self.from_stratum == Stratum::S0 && import_from.level == 0 && !base_module.is_empty() {
      let root = base_module.split('.').next().unwrap_or("");
      if self.index.s2_roots.contains(root) {
        self.diagnostics.push(
          Diagnostic::error(
            self.path,
            line,
            RULE_STRATUM_ISOLATION,
            format!(
              "Stratum S0 Python module '{}' cannot import Stratum S2 module '{base_module}'.",
              self.path
            ),
          )
          .with_span(span),
        );
      }
    }
  }

  fn resolve_module_stratum(&self, module_dot: &str) -> Option<(&RepoPath, Stratum)> {
    let target_path = lookup_module_file(module_dot, &self.index.module_to_file)?;
    let to_stratum = classify_stratum(self.index.targets, target_path.as_str())?;
    Some((target_path, to_stratum))
  }
}

fn lookup_module_file<'a>(
  module_dot: &str,
  module_to_file: &BTreeMap<String, &'a RepoPath>,
) -> Option<&'a RepoPath> {
  let mut probe = module_dot;
  loop {
    if let Some(&target_path) = module_to_file.get(probe) {
      return Some(target_path);
    }
    let (parent, _) = probe.rsplit_once('.')?;
    probe = parent;
  }
}

fn resolve_from_base_module(path: &str, import_from: &StmtImportFrom) -> Option<String> {
  if import_from.level == 0 {
    return import_from.module.as_ref().map(|m| m.as_str().to_owned());
  }
  let level = usize::try_from(import_from.level).ok()?;
  let parent_dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
  let mut parts: Vec<&str> =
    if parent_dir.is_empty() { Vec::new() } else { parent_dir.split('/').collect() };
  let pops = level.saturating_sub(1);
  if pops > parts.len() {
    return None;
  }
  parts.truncate(parts.len() - pops);
  if let Some(mod_tail) = &import_from.module {
    parts.extend(mod_tail.as_str().split('.'));
  }
  Some(parts.join("."))
}

fn extract_s2_root_name(path: &RepoPath) -> Option<&str> {
  let raw = path.as_str();
  if let Some(after_scripts) =
    raw.rsplit_once("/scripts/").map(|(_, tail)| tail).or_else(|| raw.strip_prefix("scripts/"))
  {
    let top_segment = after_scripts.split('/').next().unwrap_or("");
    let stem = top_segment.strip_suffix(".py").unwrap_or(top_segment);
    return (!stem.is_empty() && stem != "__init__").then_some(stem);
  }
  if path.file_name() == "__init__.py" {
    let parent = path.parent_dir();
    return (!parent.is_empty()).then(|| parent.rsplit_once('/').map_or(parent, |(_, leaf)| leaf));
  }
  let stem = path.file_stem();
  (stem != "__init__").then_some(stem)
}

fn range_to_span(range: ruff_text_size::TextRange, source_len: usize) -> ByteSpan {
  let end = range.end().to_usize().min(source_len);
  let start = range.start().to_usize().min(end);
  ByteSpan::new(start, end)
}

#[cfg(test)]
#[path = "python_test.rs"]
mod tests;
