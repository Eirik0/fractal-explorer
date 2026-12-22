//! Shared macro-token-aware Rust package target scanner and module-tree discovery helpers.

use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::{TokenStream, TokenTree};
use syn::{Attribute, ImplItem, Item, ItemMod, Meta, TraitItem, UseTree};

use crate::config::{has_ext, resolve_posix_join};
use crate::diagnostics::{ByteSpan, LintError, RepoPath, posix_parent_dir};
use crate::rules::comments::is_test_like_path;
use crate::rules::text_fix::LineIndex;
use crate::rules::{has_cfg_test_attrs, item_is_cfg_test};
use crate::vfs::RepoVfs;

const SKIP_STRING_PATH_ATTRS: &[&str] =
  &["allow", "cfg", "deny", "deprecated", "doc", "expect", "forbid", "warn"];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ModMatchMode {
  LongestPrefix,
  Exact,
}

pub(super) struct ScannedTarget {
  pub(super) mod_files: BTreeMap<Vec<String>, RepoPath>,
  pub(super) asts: BTreeMap<Vec<String>, syn::File>,
  pub(super) prod_idents_by_file: BTreeMap<RepoPath, BTreeSet<String>>,
  pub(super) glob_reexport_targets: BTreeSet<Vec<String>>,
}

pub(super) struct ScannedPackage {
  pub(super) manifest_rel: RepoPath,
  pub(super) manifest_raw: String,
  pub(super) parsed_manifest: toml::Value,
  pub(super) code_targets: Vec<ScannedTarget>,
  pub(super) build_script_idents: BTreeSet<String>,
}

pub(super) fn collect_package_manifests(vfs: &RepoVfs) -> Vec<RepoPath> {
  vfs
    .files()
    .iter()
    .filter(|rel| rel.as_str() == "Cargo.toml" || rel.as_str().ends_with("/Cargo.toml"))
    .cloned()
    .collect()
}

pub(super) fn find_enclosing_package_manifest(vfs: &RepoVfs, rel: &RepoPath) -> Option<RepoPath> {
  if rel.as_str() == "Cargo.toml" || rel.as_str().ends_with("/Cargo.toml") {
    return vfs.is_file(rel).then(|| rel.clone());
  }
  let mut prefix = rel.parent_dir();
  loop {
    let candidate =
      if prefix.is_empty() { "Cargo.toml".to_owned() } else { format!("{prefix}/Cargo.toml") };
    if let Some(manifest) = vfs.find_file(&candidate) {
      return Some(manifest.clone());
    }
    if prefix.is_empty() {
      return None;
    }
    prefix = posix_parent_dir(prefix);
  }
}

pub(super) fn scan_package_targets(
  vfs: &RepoVfs,
  manifest_rel: &RepoPath,
) -> Result<Option<ScannedPackage>, LintError> {
  let manifest_raw = vfs.read_utf8(manifest_rel)?.to_owned();
  let parsed_manifest: toml::Value = toml::from_str(&manifest_raw)
    .map_err(|err| LintError::Parse { path: manifest_rel.clone(), message: err.to_string() })?;
  if parsed_manifest.get("package").and_then(toml::Value::as_table).is_none() {
    return Ok(None);
  }
  let crate_dir = manifest_rel.as_str().strip_suffix("/Cargo.toml").unwrap_or("");
  let entry_files = collect_package_entry_files(vfs, crate_dir, &parsed_manifest);
  let mut code_targets = Vec::with_capacity(entry_files.len());
  for entry in entry_files {
    code_targets.push(scan_single_target(vfs, &entry)?);
  }

  let build_script_idents = match resolve_build_script_path(vfs, crate_dir, &parsed_manifest) {
    Some(rel) => {
      scan_single_target(vfs, &rel)?.prod_idents_by_file.into_values().flatten().collect()
    }
    None => BTreeSet::new(),
  };

  Ok(Some(ScannedPackage {
    manifest_rel: manifest_rel.clone(),
    manifest_raw,
    parsed_manifest,
    code_targets,
    build_script_idents,
  }))
}

pub(super) fn resolve_mod_target(
  cur_mod: &[String],
  segments: &[String],
  known_mods: &BTreeSet<Vec<String>>,
  mode: ModMatchMode,
) -> Option<Vec<String>> {
  let mut base: Vec<String>;
  let mut idx = 0usize;
  match segments.first()?.as_str() {
    "crate" => {
      base = Vec::new();
      idx = 1;
    }
    "self" => {
      base = cur_mod.to_vec();
      idx = 1;
    }
    "super" => {
      base = cur_mod.to_vec();
      while idx < segments.len() && segments[idx] == "super" {
        base.pop()?;
        idx += 1;
      }
    }
    other => {
      let mut child_try = cur_mod.to_vec();
      child_try.push(other.to_owned());
      if known_mods.contains(&child_try) {
        base = cur_mod.to_vec();
      } else {
        return None;
      }
    }
  }

  if mode == ModMatchMode::Exact {
    for seg in &segments[idx..] {
      base.push(seg.clone());
    }
    return known_mods.contains(&base).then_some(base);
  }

  let mut best = known_mods.contains(&base).then(|| base.clone());
  for seg in &segments[idx..] {
    base.push(seg.clone());
    if known_mods.contains(&base) {
      best = Some(base.clone());
    } else {
      break;
    }
  }
  best
}

pub(super) fn span_to_byte_span(
  source: &str,
  lines: &LineIndex,
  span: proc_macro2::Span,
) -> Option<(usize, ByteSpan)> {
  let start = span.start();
  let end = span.end();
  if start.line == 0 || end.line == 0 {
    return None;
  }
  let start_off = line_col_to_byte_offset(source, lines, start.line, start.column)?;
  let end_off = line_col_to_byte_offset(source, lines, end.line, end.column)?;
  let final_end = end_off.max(start_off);
  Some((start.line, ByteSpan::new(start_off, final_end)))
}

fn collect_package_entry_files(
  vfs: &RepoVfs,
  crate_dir: &str,
  parsed: &toml::Value,
) -> Vec<RepoPath> {
  let mut entries = BTreeSet::new();
  let join = |sub: &str| {
    if crate_dir.is_empty() { sub.to_owned() } else { format!("{crate_dir}/{sub}") }
  };

  if let Some(lib_path) = parsed
    .get("lib")
    .and_then(toml::Value::as_table)
    .and_then(|t| t.get("path"))
    .and_then(toml::Value::as_str)
  {
    let rel = resolve_posix_join(crate_dir, lib_path);
    if let Some(path) = vfs.find_file(&rel) {
      entries.insert(path.clone());
    }
  } else {
    let default_lib = join("src/lib.rs");
    if let Some(path) = vfs.find_file(&default_lib) {
      entries.insert(path.clone());
    }
  }

  let pkg_tbl = parsed.get("package").and_then(toml::Value::as_table);
  let autobins =
    pkg_tbl.and_then(|p| p.get("autobins")).and_then(toml::Value::as_bool).unwrap_or(true);
  let autoexamples =
    pkg_tbl.and_then(|p| p.get("autoexamples")).and_then(toml::Value::as_bool).unwrap_or(true);

  collect_explicit_target_paths(vfs, crate_dir, parsed, "bin", &mut entries);
  collect_explicit_target_paths(vfs, crate_dir, parsed, "example", &mut entries);

  if autobins {
    let default_main = join("src/main.rs");
    if let Some(path) = vfs.find_file(&default_main) {
      entries.insert(path.clone());
    }
    collect_auto_rs_entries(vfs, &join("src/bin/"), &mut entries);
  }
  if autoexamples {
    collect_auto_rs_entries(vfs, &join("examples/"), &mut entries);
  }
  entries.into_iter().collect()
}

fn collect_explicit_target_paths(
  vfs: &RepoVfs,
  crate_dir: &str,
  parsed: &toml::Value,
  section: &str,
  out: &mut BTreeSet<RepoPath>,
) {
  let Some(arr) = parsed.get(section).and_then(toml::Value::as_array) else {
    return;
  };
  for item in arr {
    let Some(tbl) = item.as_table() else {
      continue;
    };
    if let Some(raw_path) = tbl.get("path").and_then(toml::Value::as_str) {
      let rel = resolve_posix_join(crate_dir, raw_path);
      if let Some(path) = vfs.find_file(&rel) {
        out.insert(path.clone());
      }
    } else if let Some(name) = tbl.get("name").and_then(toml::Value::as_str) {
      let sub = if section == "bin" { "src/bin" } else { "examples" };
      for suffix in [format!("{sub}/{name}.rs"), format!("{sub}/{name}/main.rs")] {
        let rel = if crate_dir.is_empty() { suffix } else { format!("{crate_dir}/{suffix}") };
        if let Some(path) = vfs.find_file(&rel) {
          out.insert(path.clone());
          break;
        }
      }
    }
  }
}

fn collect_auto_rs_entries(vfs: &RepoVfs, prefix: &str, out: &mut BTreeSet<RepoPath>) {
  for rel in vfs.files() {
    let Some(rest) = rel.as_str().strip_prefix(prefix) else {
      continue;
    };
    let is_direct = !rest.contains('/') && has_ext(rest, "rs") && !is_test_like_path(rel.as_str());
    let is_subdir_main = rest.matches('/').count() == 1 && rest.ends_with("/main.rs");
    if is_direct || is_subdir_main {
      out.insert(rel.clone());
    }
  }
}

fn resolve_build_script_path(
  vfs: &RepoVfs,
  crate_dir: &str,
  parsed: &toml::Value,
) -> Option<RepoPath> {
  let pkg = parsed.get("package").and_then(toml::Value::as_table)?;
  match pkg.get("build") {
    Some(toml::Value::Boolean(false)) => None,
    Some(toml::Value::String(custom)) => {
      let rel = resolve_posix_join(crate_dir, custom);
      vfs.find_file(&rel).cloned()
    }
    _ => {
      let rel =
        if crate_dir.is_empty() { "build.rs".to_owned() } else { format!("{crate_dir}/build.rs") };
      vfs.find_file(&rel).cloned()
    }
  }
}

fn scan_single_target(vfs: &RepoVfs, root_file: &RepoPath) -> Result<ScannedTarget, LintError> {
  let mut walk = ModTreeWalk::default();
  walk.discover(vfs, &Vec::new(), root_file)?;
  let ModTreeWalk { mod_files, asts, .. } = walk;

  let known_mods: BTreeSet<Vec<String>> = mod_files.keys().cloned().collect();
  let mut prod_idents_by_file = BTreeMap::new();
  let mut glob_reexport_targets = BTreeSet::new();

  for (mod_path, parsed) in &asts {
    if let Some(rel) = mod_files.get(mod_path) {
      prod_idents_by_file.insert(rel.clone(), collect_prod_idents_in_file(parsed));
    }
    collect_glob_use_targets(mod_path, &parsed.items, &known_mods, &mut glob_reexport_targets);
  }
  Ok(ScannedTarget { mod_files, asts, prod_idents_by_file, glob_reexport_targets })
}

#[derive(Default)]
struct ModTreeWalk {
  active_files: BTreeSet<RepoPath>,
  mod_files: BTreeMap<Vec<String>, RepoPath>,
  asts: BTreeMap<Vec<String>, syn::File>,
}

impl ModTreeWalk {
  fn discover(
    &mut self,
    vfs: &RepoVfs,
    mod_path: &[String],
    rel_file: &RepoPath,
  ) -> Result<(), LintError> {
    if !vfs.is_file(rel_file) || !self.active_files.insert(rel_file.clone()) {
      return Ok(());
    }
    let outcome = self.discover_active(vfs, mod_path, rel_file);
    self.active_files.remove(rel_file);
    outcome
  }

  fn discover_active(
    &mut self,
    vfs: &RepoVfs,
    mod_path: &[String],
    rel_file: &RepoPath,
  ) -> Result<(), LintError> {
    let raw = vfs.read_utf8(rel_file)?;
    let Ok(parsed) = syn::parse_file(raw) else {
      return Ok(());
    };
    self.mod_files.insert(mod_path.to_vec(), rel_file.clone());
    let is_crate_root = mod_path.is_empty();

    for item in &parsed.items {
      if let Item::Mod(item_mod) = item
        && !has_cfg_test_attrs(&item_mod.attrs)
        && item_mod.content.is_none()
      {
        let mut child_mod_path = mod_path.to_vec();
        child_mod_path.push(item_mod.ident.to_string());
        if let Some(child_rel) = resolve_child_mod_file(vfs, rel_file, is_crate_root, item_mod) {
          self.discover(vfs, &child_mod_path, &child_rel)?;
        }
      }
    }
    self.asts.insert(mod_path.to_vec(), parsed);
    Ok(())
  }
}

fn resolve_child_mod_file(
  vfs: &RepoVfs,
  parent_rel: &RepoPath,
  is_crate_root: bool,
  item_mod: &ItemMod,
) -> Option<RepoPath> {
  let parent_dir = parent_rel.parent_dir();
  for attr in &item_mod.attrs {
    if attr.path().is_ident("path")
      && let Ok(nv) = attr.meta.require_name_value()
      && let syn::Expr::Lit(el) = &nv.value
      && let syn::Lit::Str(s) = &el.lit
    {
      let candidate = resolve_posix_join(parent_dir, &s.value());
      return vfs.find_file(&candidate).cloned();
    }
  }
  let child = item_mod.ident.to_string();
  let stem = parent_rel.file_stem();
  let search_dir = if is_crate_root || stem == "mod" {
    parent_dir.to_owned()
  } else if parent_dir.is_empty() {
    stem.to_owned()
  } else {
    format!("{parent_dir}/{stem}")
  };
  let direct =
    if search_dir.is_empty() { format!("{child}.rs") } else { format!("{search_dir}/{child}.rs") };
  if let Some(path) = vfs.find_file(&direct) {
    return Some(path.clone());
  }
  let nested = if search_dir.is_empty() {
    format!("{child}/mod.rs")
  } else {
    format!("{search_dir}/{child}/mod.rs")
  };
  vfs.find_file(&nested).cloned()
}

fn collect_prod_idents_in_file(parsed: &syn::File) -> BTreeSet<String> {
  let mut collector = ProdIdentCollector { idents: BTreeSet::new() };
  for attr in &parsed.attrs {
    syn::visit::Visit::visit_attribute(&mut collector, attr);
  }
  for item in &parsed.items {
    if !item_is_cfg_test(item) {
      syn::visit::Visit::visit_item(&mut collector, item);
    }
  }
  collector.idents
}

fn collect_glob_use_targets(
  cur_mod: &[String],
  items: &[Item],
  known_mods: &BTreeSet<Vec<String>>,
  out: &mut BTreeSet<Vec<String>>,
) {
  for item in items {
    if let Item::Use(item_use) = item
      && !has_cfg_test_attrs(&item_use.attrs)
    {
      let mut prefixes = Vec::new();
      collect_glob_prefixes(&item_use.tree, &mut Vec::new(), &mut prefixes);
      for segments in prefixes {
        if let Some(target) =
          resolve_mod_target(cur_mod, &segments, known_mods, ModMatchMode::Exact)
        {
          out.insert(target);
        }
      }
    }
  }
}

fn collect_glob_prefixes(tree: &UseTree, cur: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
  match tree {
    UseTree::Path(p) => {
      cur.push(p.ident.to_string());
      collect_glob_prefixes(&p.tree, cur, out);
      cur.pop();
    }
    UseTree::Glob(_) => out.push(cur.clone()),
    UseTree::Group(g) => {
      for child in &g.items {
        collect_glob_prefixes(child, cur, out);
      }
    }
    UseTree::Name(_) | UseTree::Rename(_) => {}
  }
}

fn line_col_to_byte_offset(
  source: &str,
  lines: &LineIndex,
  line_1: usize,
  col_chars: usize,
) -> Option<usize> {
  if line_1 == 0 || line_1 > lines.line_count() {
    return None;
  }
  let base = lines.line_start(line_1);
  let text = lines.line_text(source, line_1);
  let mut byte_in_line = 0usize;
  for (idx, ch) in text.chars().enumerate() {
    if idx == col_chars {
      return Some(base + byte_in_line);
    }
    byte_in_line += ch.len_utf8();
  }
  Some(base + byte_in_line)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum StringPathMode {
  Ignore,
  Parse,
}

struct ProdIdentCollector {
  idents: BTreeSet<String>,
}

impl<'ast> syn::visit::Visit<'ast> for ProdIdentCollector {
  fn visit_item(&mut self, node: &'ast Item) {
    if !item_is_cfg_test(node) {
      syn::visit::visit_item(self, node);
    }
  }

  fn visit_impl_item(&mut self, node: &'ast ImplItem) {
    let attrs = match node {
      ImplItem::Const(i) => Some(i.attrs.as_slice()),
      ImplItem::Fn(i) => Some(i.attrs.as_slice()),
      ImplItem::Type(i) => Some(i.attrs.as_slice()),
      ImplItem::Macro(i) => Some(i.attrs.as_slice()),
      _ => None,
    };
    if !attrs.is_some_and(has_cfg_test_attrs) {
      syn::visit::visit_impl_item(self, node);
    }
  }

  fn visit_trait_item(&mut self, node: &'ast TraitItem) {
    let attrs = match node {
      TraitItem::Const(i) => Some(i.attrs.as_slice()),
      TraitItem::Fn(i) => Some(i.attrs.as_slice()),
      TraitItem::Type(i) => Some(i.attrs.as_slice()),
      TraitItem::Macro(i) => Some(i.attrs.as_slice()),
      _ => None,
    };
    if !attrs.is_some_and(has_cfg_test_attrs) {
      syn::visit::visit_trait_item(self, node);
    }
  }

  fn visit_path(&mut self, node: &'ast syn::Path) {
    for seg in &node.segments {
      self.idents.insert(seg.ident.to_string());
    }
    syn::visit::visit_path(self, node);
  }

  fn visit_use_path(&mut self, node: &'ast syn::UsePath) {
    self.idents.insert(node.ident.to_string());
    syn::visit::visit_use_path(self, node);
  }

  fn visit_use_name(&mut self, node: &'ast syn::UseName) {
    self.idents.insert(node.ident.to_string());
  }

  fn visit_use_rename(&mut self, node: &'ast syn::UseRename) {
    self.idents.insert(node.ident.to_string());
  }

  fn visit_item_extern_crate(&mut self, node: &'ast syn::ItemExternCrate) {
    self.idents.insert(node.ident.to_string());
    syn::visit::visit_item_extern_crate(self, node);
  }

  fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
    self.idents.insert(node.method.to_string());
    syn::visit::visit_expr_method_call(self, node);
  }

  fn visit_attribute(&mut self, node: &'ast Attribute) {
    for seg in &node.path().segments {
      self.idents.insert(seg.ident.to_string());
    }
    if let Meta::List(list) = &node.meta {
      let mode = if node
        .path()
        .get_ident()
        .is_some_and(|id| SKIP_STRING_PATH_ATTRS.iter().any(|skip| id == skip))
      {
        StringPathMode::Ignore
      } else {
        StringPathMode::Parse
      };
      collect_token_stream_idents(&list.tokens, mode, &mut self.idents);
    }
    syn::visit::visit_attribute(self, node);
  }

  fn visit_macro(&mut self, node: &'ast syn::Macro) {
    for seg in &node.path.segments {
      self.idents.insert(seg.ident.to_string());
    }
    collect_token_stream_idents(&node.tokens, StringPathMode::Ignore, &mut self.idents);
    syn::visit::visit_macro(self, node);
  }
}

fn collect_token_stream_idents(
  stream: &TokenStream,
  string_paths: StringPathMode,
  out: &mut BTreeSet<String>,
) {
  for tt in stream.clone() {
    match tt {
      TokenTree::Ident(ident) => {
        out.insert(ident.to_string());
      }
      TokenTree::Group(group) => collect_token_stream_idents(&group.stream(), string_paths, out),
      TokenTree::Literal(lit) if string_paths == StringPathMode::Parse => {
        if let Ok(lit_str) = syn::parse2::<syn::LitStr>(TokenStream::from(TokenTree::Literal(lit)))
          && let Ok(path) = syn::parse_str::<syn::Path>(&lit_str.value())
        {
          for seg in &path.segments {
            out.insert(seg.ident.to_string());
          }
        }
      }
      TokenTree::Punct(_) | TokenTree::Literal(_) => {}
    }
  }
}

#[cfg(test)]
#[path = "scan_test.rs"]
mod tests;
