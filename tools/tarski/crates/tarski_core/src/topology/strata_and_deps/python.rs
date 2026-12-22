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
  pub(crate) target_rel: &'a RepoPath,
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
    let py_files: Vec<&'a RepoPath> = all_files.iter().filter(|rel| rel.has_ext("py")).collect();
    let module_to_file = build_python_module_index(&py_files);
    let mut s2_roots = BTreeSet::new();
    for rel in &py_files {
      if classify_stratum(targets, rel.as_str()) != Some(Stratum::S2) {
        continue;
      }
      if let Some(root) = extract_s2_root_name(rel)
        && !root.is_empty()
      {
        s2_roots.insert(root.to_owned());
      }
    }
    Self { targets, module_to_file, s2_roots }
  }

  pub(super) fn check_file(
    &self,
    rel: &RepoPath,
    from_stratum: Stratum,
    source: &str,
    diags: &mut Vec<Diagnostic>,
  ) {
    if !source.contains("import") || source.contains('\0') {
      return;
    }
    let parsed = parse_python_315(source);
    let mut visitor = PythonStratumVisitor { rel, from_stratum, source, index: self, diags };
    for stmt in &parsed.syntax().body {
      visitor.visit_stmt(stmt);
    }
  }
}

pub(super) fn collect_python_import_pairs(
  vfs: &RepoVfs,
  pairs: &mut BTreeSet<(RepoPath, RepoPath)>,
) {
  let py_files: Vec<&RepoPath> = vfs.files().iter().filter(|rel| rel.has_ext("py")).collect();
  if py_files.is_empty() {
    return;
  }
  let module_to_file = build_python_module_index(&py_files);
  for rel in py_files {
    if let Ok(src) = vfs.read_utf8(rel) {
      for resolved in resolve_python_file_imports(rel.as_str(), src, &module_to_file) {
        insert_undirected_pair(pairs, rel, resolved.target_rel);
      }
    }
  }
}

pub(crate) fn build_python_module_index<'a>(
  py_files: &[&'a RepoPath],
) -> BTreeMap<String, &'a RepoPath> {
  let mut index = BTreeMap::new();
  for &rel in py_files {
    let rel_str = rel.as_str();
    let without_py = rel_str.strip_suffix(".py").unwrap_or(rel_str);
    if without_py != "__init__" {
      let mod_rel = without_py.strip_suffix("/__init__").unwrap_or(without_py);
      index.insert(mod_rel.replace('/', "."), rel);
    }
    if let Some((_, after_scripts)) = without_py.rsplit_once("/scripts/")
      && after_scripts != "__init__"
    {
      let script_mod =
        after_scripts.strip_suffix("/__init__").unwrap_or(after_scripts).replace('/', ".");
      index.entry(script_mod).or_insert(rel);
    }
  }
  index
}

pub(crate) fn resolve_python_file_imports<'a>(
  rel: &str,
  source: &str,
  module_to_file: &BTreeMap<String, &'a RepoPath>,
) -> Vec<ResolvedPythonImport<'a>> {
  if !source.contains("import") || source.contains('\0') {
    return Vec::new();
  }
  let parsed = parse_python_315(source);
  let mut collector = PythonImportCollector { rel, source, module_to_file, resolved: Vec::new() };
  for stmt in &parsed.syntax().body {
    collector.visit_stmt(stmt);
  }
  collector.resolved
}

struct PythonImportCollector<'a, 'b> {
  rel: &'a str,
  source: &'a str,
  module_to_file: &'a BTreeMap<String, &'b RepoPath>,
  resolved: Vec<ResolvedPythonImport<'b>>,
}

impl<'a> Visitor<'a> for PythonImportCollector<'_, '_> {
  fn visit_stmt(&mut self, stmt: &'a Stmt) {
    match stmt {
      Stmt::Import(imp) => {
        for alias in &imp.names {
          if let Some(target_rel) = lookup_module_file(alias.name.as_str(), self.module_to_file) {
            let span = range_to_span(alias.name.range, self.source.len());
            let line = line_number_at_offset(self.source, span.start());
            self.resolved.push(ResolvedPythonImport { target_rel, line, span });
          }
        }
      }
      Stmt::ImportFrom(imp_from) => {
        let Some(base_module) = resolve_from_base_module(self.rel, imp_from) else {
          walk_stmt(self, stmt);
          return;
        };
        let span = range_to_span(imp_from.range, self.source.len());
        let line = line_number_at_offset(self.source, span.start());
        for alias in &imp_from.names {
          let alias_name = alias.name.as_str();
          let candidate = if alias_name == "*" || base_module.is_empty() {
            if alias_name == "*" { base_module.clone() } else { alias_name.to_owned() }
          } else {
            format!("{base_module}.{alias_name}")
          };
          if !candidate.is_empty()
            && let Some(target_rel) = lookup_module_file(&candidate, self.module_to_file)
          {
            self.resolved.push(ResolvedPythonImport { target_rel, line, span });
          }
        }
      }
      _ => {}
    }
    walk_stmt(self, stmt);
  }
}

struct PythonStratumVisitor<'a, 'b> {
  rel: &'a RepoPath,
  from_stratum: Stratum,
  source: &'a str,
  index: &'a PythonStratumIndex<'b>,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'a> Visitor<'a> for PythonStratumVisitor<'_, '_> {
  fn visit_stmt(&mut self, stmt: &'a Stmt) {
    match stmt {
      Stmt::Import(imp) => self.check_import(imp),
      Stmt::ImportFrom(imp_from) => self.check_import_from(imp_from),
      _ => {}
    }
    walk_stmt(self, stmt);
  }
}

impl PythonStratumVisitor<'_, '_> {
  fn check_import(&mut self, imp: &StmtImport) {
    for alias in &imp.names {
      let mod_name = alias.name.as_str();
      let span = range_to_span(alias.name.range, self.source.len());
      let line = line_number_at_offset(self.source, span.start());
      if let Some((target_rel, to_stratum)) = self.resolve_module_stratum(mod_name) {
        if to_stratum != self.from_stratum {
          self.diags.push(
            Diagnostic::error(
              self.rel,
              line,
              RULE_STRATUM_ISOLATION,
              format!(
                "Stratum {:?} Python module '{}' cannot import {:?} module '{target_rel}'.",
                self.from_stratum, self.rel, to_stratum
              ),
            )
            .with_span(span),
          );
        }
      } else if self.from_stratum == Stratum::S0 {
        let root = mod_name.split('.').next().unwrap_or("");
        if self.index.s2_roots.contains(root) {
          self.diags.push(
            Diagnostic::error(
              self.rel,
              line,
              RULE_STRATUM_ISOLATION,
              format!(
                "Stratum S0 Python module '{}' cannot import Stratum S2 module '{mod_name}'.",
                self.rel
              ),
            )
            .with_span(span),
          );
        }
      }
    }
  }

  fn check_import_from(&mut self, imp_from: &StmtImportFrom) {
    let span = range_to_span(imp_from.range, self.source.len());
    let line = line_number_at_offset(self.source, span.start());
    let Some(base_module) = resolve_from_base_module(self.rel.as_str(), imp_from) else {
      return;
    };

    let mut resolved_any = false;
    for alias in &imp_from.names {
      let alias_name = alias.name.as_str();
      let candidate = if alias_name == "*" || base_module.is_empty() {
        if alias_name == "*" { base_module.clone() } else { alias_name.to_owned() }
      } else {
        format!("{base_module}.{alias_name}")
      };
      if !candidate.is_empty()
        && let Some((target_rel, to_stratum)) = self.resolve_module_stratum(&candidate)
      {
        resolved_any = true;
        if to_stratum != self.from_stratum {
          self.diags.push(
            Diagnostic::error(
              self.rel,
              line,
              RULE_STRATUM_ISOLATION,
              format!(
                "Stratum {:?} Python module '{}' cannot import {:?} module '{target_rel}'.",
                self.from_stratum, self.rel, to_stratum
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

    if self.from_stratum == Stratum::S0 && imp_from.level == 0 && !base_module.is_empty() {
      let root = base_module.split('.').next().unwrap_or("");
      if self.index.s2_roots.contains(root) {
        self.diags.push(
          Diagnostic::error(
            self.rel,
            line,
            RULE_STRATUM_ISOLATION,
            format!(
              "Stratum S0 Python module '{}' cannot import Stratum S2 module '{base_module}'.",
              self.rel
            ),
          )
          .with_span(span),
        );
      }
    }
  }

  fn resolve_module_stratum(&self, module_dot: &str) -> Option<(&RepoPath, Stratum)> {
    let target_rel = lookup_module_file(module_dot, &self.index.module_to_file)?;
    let to_stratum = classify_stratum(self.index.targets, target_rel.as_str())?;
    Some((target_rel, to_stratum))
  }
}

fn lookup_module_file<'a>(
  module_dot: &str,
  module_to_file: &BTreeMap<String, &'a RepoPath>,
) -> Option<&'a RepoPath> {
  let mut probe = module_dot;
  loop {
    if let Some(&target_rel) = module_to_file.get(probe) {
      return Some(target_rel);
    }
    let (parent, _) = probe.rsplit_once('.')?;
    probe = parent;
  }
}

fn resolve_from_base_module(rel: &str, imp_from: &StmtImportFrom) -> Option<String> {
  if imp_from.level == 0 {
    return imp_from.module.as_ref().map(|m| m.as_str().to_owned());
  }
  let level = usize::try_from(imp_from.level).ok()?;
  let parent_dir = rel.rsplit_once('/').map_or("", |(dir, _)| dir);
  let mut parts: Vec<&str> =
    if parent_dir.is_empty() { Vec::new() } else { parent_dir.split('/').collect() };
  let pops = level.saturating_sub(1);
  if pops > parts.len() {
    return None;
  }
  parts.truncate(parts.len() - pops);
  if let Some(mod_tail) = &imp_from.module {
    parts.extend(mod_tail.as_str().split('.'));
  }
  Some(parts.join("."))
}

fn extract_s2_root_name(rel: &RepoPath) -> Option<&str> {
  let raw = rel.as_str();
  if let Some(after_scripts) =
    raw.rsplit_once("/scripts/").map(|(_, tail)| tail).or_else(|| raw.strip_prefix("scripts/"))
  {
    let top_seg = after_scripts.split('/').next().unwrap_or("");
    let stem = top_seg.strip_suffix(".py").unwrap_or(top_seg);
    return (!stem.is_empty() && stem != "__init__").then_some(stem);
  }
  if rel.file_name() == "__init__.py" {
    let parent = rel.parent_dir();
    return (!parent.is_empty()).then(|| parent.rsplit_once('/').map_or(parent, |(_, leaf)| leaf));
  }
  let stem = rel.file_stem();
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
