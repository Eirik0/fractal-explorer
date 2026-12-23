//! Shared macro-token-aware Rust package target scanner and module-tree discovery helpers.

use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::{TokenStream, TokenTree};
use syn::{Attribute, ImplItem, Item, ItemMod, Meta, TraitItem, UseTree};

use crate::config::{has_extension, resolve_posix_join};
use crate::diagnostics::{ByteSpan, RepoPath, TarskiError, posix_parent_dir};
use crate::rules::comments::is_test_like_path;
use crate::rules::text_fix::LineIndex;
use crate::rules::{has_cfg_test_attributes, item_is_cfg_test};
use crate::vfs::RepoVfs;

const SKIP_STRING_PATH_ATTRIBUTES: &[&str] =
  &["allow", "cfg", "deny", "deprecated", "doc", "expect", "forbid", "warn"];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ModMatchMode {
  LongestPrefix,
  Exact,
}

pub(super) struct ScannedTarget {
  pub(super) mod_files: BTreeMap<Vec<String>, RepoPath>,
  pub(super) asts: BTreeMap<Vec<String>, syn::File>,
  pub(super) prod_identifiers_by_file: BTreeMap<RepoPath, BTreeSet<String>>,
  pub(super) glob_reexport_targets: BTreeSet<Vec<String>>,
}

pub(super) struct ScannedPackage {
  pub(super) manifest_path: RepoPath,
  pub(super) manifest_raw: String,
  pub(super) parsed_manifest: toml::Value,
  pub(super) code_targets: Vec<ScannedTarget>,
  pub(super) build_script_identifiers: BTreeSet<String>,
}

pub(super) fn collect_package_manifests(vfs: &RepoVfs) -> Vec<RepoPath> {
  vfs
    .files()
    .iter()
    .filter(|path| path.as_str() == "Cargo.toml" || path.as_str().ends_with("/Cargo.toml"))
    .cloned()
    .collect()
}

pub(super) fn find_enclosing_package_manifest(vfs: &RepoVfs, path: &RepoPath) -> Option<RepoPath> {
  if path.as_str() == "Cargo.toml" || path.as_str().ends_with("/Cargo.toml") {
    return vfs.is_file(path).then(|| path.clone());
  }
  let mut prefix = path.parent_dir();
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
  manifest_path: &RepoPath,
) -> Result<Option<ScannedPackage>, TarskiError> {
  let manifest_raw = vfs.read_utf8(manifest_path)?.to_owned();
  let parsed_manifest: toml::Value = toml::from_str(&manifest_raw).map_err(|error| {
    TarskiError::Parse { path: manifest_path.clone(), message: error.to_string() }
  })?;
  if parsed_manifest.get("package").and_then(toml::Value::as_table).is_none() {
    return Ok(None);
  }
  let crate_dir = manifest_path.as_str().strip_suffix("/Cargo.toml").unwrap_or("");
  let entry_files = collect_package_entry_files(vfs, crate_dir, &parsed_manifest);
  let mut code_targets = Vec::with_capacity(entry_files.len());
  for entry in entry_files {
    code_targets.push(scan_single_target(vfs, &entry)?);
  }

  let build_script_identifiers = match resolve_build_script_path(vfs, crate_dir, &parsed_manifest) {
    Some(path) => {
      scan_single_target(vfs, &path)?.prod_identifiers_by_file.into_values().flatten().collect()
    }
    None => BTreeSet::new(),
  };

  Ok(Some(ScannedPackage {
    manifest_path: manifest_path.clone(),
    manifest_raw,
    parsed_manifest,
    code_targets,
    build_script_identifiers,
  }))
}

pub(super) fn resolve_mod_target(
  current_mod: &[String],
  segments: &[String],
  known_mods: &BTreeSet<Vec<String>>,
  mode: ModMatchMode,
) -> Option<Vec<String>> {
  let mut base: Vec<String>;
  let mut index = 0usize;
  match segments.first()?.as_str() {
    "crate" => {
      base = Vec::new();
      index = 1;
    }
    "self" => {
      base = current_mod.to_vec();
      index = 1;
    }
    "super" => {
      base = current_mod.to_vec();
      while index < segments.len() && segments[index] == "super" {
        base.pop()?;
        index += 1;
      }
    }
    other => {
      let mut child_try = current_mod.to_vec();
      child_try.push(other.to_owned());
      if known_mods.contains(&child_try) {
        base = current_mod.to_vec();
      } else {
        return None;
      }
    }
  }

  if mode == ModMatchMode::Exact {
    for segment in &segments[index..] {
      base.push(segment.clone());
    }
    return known_mods.contains(&base).then_some(base);
  }

  let mut best = known_mods.contains(&base).then(|| base.clone());
  for segment in &segments[index..] {
    base.push(segment.clone());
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
  let start_off = line_column_to_byte_offset(source, lines, start.line, start.column)?;
  let end_off = line_column_to_byte_offset(source, lines, end.line, end.column)?;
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
    let candidate_path = resolve_posix_join(crate_dir, lib_path);
    if let Some(path) = vfs.find_file(&candidate_path) {
      entries.insert(path.clone());
    }
  } else {
    let default_lib = join("src/lib.rs");
    if let Some(path) = vfs.find_file(&default_lib) {
      entries.insert(path.clone());
    }
  }

  let package_table = parsed.get("package").and_then(toml::Value::as_table);
  let autobins =
    package_table.and_then(|p| p.get("autobins")).and_then(toml::Value::as_bool).unwrap_or(true);
  let autoexamples = package_table
    .and_then(|p| p.get("autoexamples"))
    .and_then(toml::Value::as_bool)
    .unwrap_or(true);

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
  let Some(array) = parsed.get(section).and_then(toml::Value::as_array) else {
    return;
  };
  for item in array {
    let Some(table) = item.as_table() else {
      continue;
    };
    if let Some(raw_path) = table.get("path").and_then(toml::Value::as_str) {
      let candidate_path = resolve_posix_join(crate_dir, raw_path);
      if let Some(path) = vfs.find_file(&candidate_path) {
        out.insert(path.clone());
      }
    } else if let Some(name) = table.get("name").and_then(toml::Value::as_str) {
      let sub = if section == "bin" { "src/bin" } else { "examples" };
      for suffix in [format!("{sub}/{name}.rs"), format!("{sub}/{name}/main.rs")] {
        let candidate_path =
          if crate_dir.is_empty() { suffix } else { format!("{crate_dir}/{suffix}") };
        if let Some(path) = vfs.find_file(&candidate_path) {
          out.insert(path.clone());
          break;
        }
      }
    }
  }
}

fn collect_auto_rs_entries(vfs: &RepoVfs, prefix: &str, out: &mut BTreeSet<RepoPath>) {
  for path in vfs.files() {
    let Some(rest) = path.as_str().strip_prefix(prefix) else {
      continue;
    };
    let is_direct =
      !rest.contains('/') && has_extension(rest, "rs") && !is_test_like_path(path.as_str());
    let is_subdir_main = rest.matches('/').count() == 1 && rest.ends_with("/main.rs");
    if is_direct || is_subdir_main {
      out.insert(path.clone());
    }
  }
}

fn resolve_build_script_path(
  vfs: &RepoVfs,
  crate_dir: &str,
  parsed: &toml::Value,
) -> Option<RepoPath> {
  let package = parsed.get("package").and_then(toml::Value::as_table)?;
  match package.get("build") {
    Some(toml::Value::Boolean(false)) => None,
    Some(toml::Value::String(custom)) => {
      let candidate_path = resolve_posix_join(crate_dir, custom);
      vfs.find_file(&candidate_path).cloned()
    }
    _ => {
      let candidate_path =
        if crate_dir.is_empty() { "build.rs".to_owned() } else { format!("{crate_dir}/build.rs") };
      vfs.find_file(&candidate_path).cloned()
    }
  }
}

fn scan_single_target(vfs: &RepoVfs, root_file: &RepoPath) -> Result<ScannedTarget, TarskiError> {
  let mut walk = ModTreeWalk::default();
  walk.discover(vfs, &Vec::new(), root_file)?;
  let ModTreeWalk { mod_files, asts, .. } = walk;

  let known_mods: BTreeSet<Vec<String>> = mod_files.keys().cloned().collect();
  let mut prod_identifiers_by_file = BTreeMap::new();
  let mut glob_reexport_targets = BTreeSet::new();

  for (mod_path, parsed) in &asts {
    if let Some(path) = mod_files.get(mod_path) {
      prod_identifiers_by_file.insert(path.clone(), collect_prod_identifiers_in_file(parsed));
    }
    collect_glob_use_targets(mod_path, &parsed.items, &known_mods, &mut glob_reexport_targets);
  }
  Ok(ScannedTarget { mod_files, asts, prod_identifiers_by_file, glob_reexport_targets })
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
    file_path: &RepoPath,
  ) -> Result<(), TarskiError> {
    if !vfs.is_file(file_path) || !self.active_files.insert(file_path.clone()) {
      return Ok(());
    }
    let outcome = self.discover_active(vfs, mod_path, file_path);
    self.active_files.remove(file_path);
    outcome
  }

  fn discover_active(
    &mut self,
    vfs: &RepoVfs,
    mod_path: &[String],
    file_path: &RepoPath,
  ) -> Result<(), TarskiError> {
    let raw = vfs.read_utf8(file_path)?;
    let Ok(parsed) = syn::parse_file(raw) else {
      return Ok(());
    };
    self.mod_files.insert(mod_path.to_vec(), file_path.clone());
    let is_crate_root = mod_path.is_empty();

    for item in &parsed.items {
      if let Item::Mod(item_mod) = item
        && !has_cfg_test_attributes(&item_mod.attrs)
        && item_mod.content.is_none()
      {
        let mut child_mod_path = mod_path.to_vec();
        child_mod_path.push(item_mod.ident.to_string());
        if let Some(child_path) = resolve_child_mod_file(vfs, file_path, is_crate_root, item_mod) {
          self.discover(vfs, &child_mod_path, &child_path)?;
        }
      }
    }
    self.asts.insert(mod_path.to_vec(), parsed);
    Ok(())
  }
}

fn resolve_child_mod_file(
  vfs: &RepoVfs,
  parent_path: &RepoPath,
  is_crate_root: bool,
  item_mod: &ItemMod,
) -> Option<RepoPath> {
  let parent_dir = parent_path.parent_dir();
  for attribute in &item_mod.attrs {
    if attribute.path().is_ident("path")
      && let Ok(nv) = attribute.meta.require_name_value()
      && let syn::Expr::Lit(literal) = &nv.value
      && let syn::Lit::Str(s) = &literal.lit
    {
      let candidate = resolve_posix_join(parent_dir, &s.value());
      return vfs.find_file(&candidate).cloned();
    }
  }
  let child = item_mod.ident.to_string();
  let stem = parent_path.file_stem();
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

fn collect_prod_identifiers_in_file(parsed: &syn::File) -> BTreeSet<String> {
  let mut collector = ProdIdentifierCollector { identifiers: BTreeSet::new() };
  for attribute in &parsed.attrs {
    syn::visit::Visit::visit_attribute(&mut collector, attribute);
  }
  for item in &parsed.items {
    if !item_is_cfg_test(item) {
      syn::visit::Visit::visit_item(&mut collector, item);
    }
  }
  collector.identifiers
}

fn collect_glob_use_targets(
  current_mod: &[String],
  items: &[Item],
  known_mods: &BTreeSet<Vec<String>>,
  out: &mut BTreeSet<Vec<String>>,
) {
  for item in items {
    if let Item::Use(item_use) = item
      && !has_cfg_test_attributes(&item_use.attrs)
    {
      let mut prefixes = Vec::new();
      collect_glob_prefixes(&item_use.tree, &mut Vec::new(), &mut prefixes);
      for segments in prefixes {
        if let Some(target) =
          resolve_mod_target(current_mod, &segments, known_mods, ModMatchMode::Exact)
        {
          out.insert(target);
        }
      }
    }
  }
}

fn collect_glob_prefixes(tree: &UseTree, current: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
  match tree {
    UseTree::Path(p) => {
      current.push(p.ident.to_string());
      collect_glob_prefixes(&p.tree, current, out);
      current.pop();
    }
    UseTree::Glob(_) => out.push(current.clone()),
    UseTree::Group(g) => {
      for child in &g.items {
        collect_glob_prefixes(child, current, out);
      }
    }
    UseTree::Name(_) | UseTree::Rename(_) => {}
  }
}

fn line_column_to_byte_offset(
  source: &str,
  lines: &LineIndex,
  line_1: usize,
  column_chars: usize,
) -> Option<usize> {
  if line_1 == 0 || line_1 > lines.line_count() {
    return None;
  }
  let base = lines.line_start(line_1);
  let text = lines.line_text(source, line_1);
  let mut byte_in_line = 0usize;
  for (i, character) in text.chars().enumerate() {
    if i == column_chars {
      return Some(base + byte_in_line);
    }
    byte_in_line += character.len_utf8();
  }
  Some(base + byte_in_line)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum StringPathMode {
  Ignore,
  Parse,
}

struct ProdIdentifierCollector {
  identifiers: BTreeSet<String>,
}

impl<'ast> syn::visit::Visit<'ast> for ProdIdentifierCollector {
  fn visit_item(&mut self, node: &'ast Item) {
    if !item_is_cfg_test(node) {
      syn::visit::visit_item(self, node);
    }
  }

  fn visit_impl_item(&mut self, node: &'ast ImplItem) {
    let attributes = match node {
      ImplItem::Const(i) => Some(i.attrs.as_slice()),
      ImplItem::Fn(i) => Some(i.attrs.as_slice()),
      ImplItem::Type(i) => Some(i.attrs.as_slice()),
      ImplItem::Macro(i) => Some(i.attrs.as_slice()),
      _ => None,
    };
    if !attributes.is_some_and(has_cfg_test_attributes) {
      syn::visit::visit_impl_item(self, node);
    }
  }

  fn visit_trait_item(&mut self, node: &'ast TraitItem) {
    let attributes = match node {
      TraitItem::Const(i) => Some(i.attrs.as_slice()),
      TraitItem::Fn(i) => Some(i.attrs.as_slice()),
      TraitItem::Type(i) => Some(i.attrs.as_slice()),
      TraitItem::Macro(i) => Some(i.attrs.as_slice()),
      _ => None,
    };
    if !attributes.is_some_and(has_cfg_test_attributes) {
      syn::visit::visit_trait_item(self, node);
    }
  }

  fn visit_path(&mut self, node: &'ast syn::Path) {
    for segment in &node.segments {
      self.identifiers.insert(segment.ident.to_string());
    }
    syn::visit::visit_path(self, node);
  }

  fn visit_use_path(&mut self, node: &'ast syn::UsePath) {
    self.identifiers.insert(node.ident.to_string());
    syn::visit::visit_use_path(self, node);
  }

  fn visit_use_name(&mut self, node: &'ast syn::UseName) {
    self.identifiers.insert(node.ident.to_string());
  }

  fn visit_use_rename(&mut self, node: &'ast syn::UseRename) {
    self.identifiers.insert(node.ident.to_string());
  }

  fn visit_item_extern_crate(&mut self, node: &'ast syn::ItemExternCrate) {
    self.identifiers.insert(node.ident.to_string());
    syn::visit::visit_item_extern_crate(self, node);
  }

  fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
    self.identifiers.insert(node.method.to_string());
    syn::visit::visit_expr_method_call(self, node);
  }

  fn visit_attribute(&mut self, node: &'ast Attribute) {
    for segment in &node.path().segments {
      self.identifiers.insert(segment.ident.to_string());
    }
    if let Meta::List(list) = &node.meta {
      let mode = if node
        .path()
        .get_ident()
        .is_some_and(|id| SKIP_STRING_PATH_ATTRIBUTES.iter().any(|skip| id == skip))
      {
        StringPathMode::Ignore
      } else {
        StringPathMode::Parse
      };
      collect_token_stream_identifiers(&list.tokens, mode, &mut self.identifiers);
    }
    syn::visit::visit_attribute(self, node);
  }

  fn visit_macro(&mut self, node: &'ast syn::Macro) {
    for segment in &node.path.segments {
      self.identifiers.insert(segment.ident.to_string());
    }
    collect_token_stream_identifiers(&node.tokens, StringPathMode::Ignore, &mut self.identifiers);
    syn::visit::visit_macro(self, node);
  }
}

fn collect_token_stream_identifiers(
  stream: &TokenStream,
  string_paths: StringPathMode,
  out: &mut BTreeSet<String>,
) {
  for tt in stream.clone() {
    match tt {
      TokenTree::Ident(identifier) => {
        out.insert(identifier.to_string());
      }
      TokenTree::Group(group) => {
        collect_token_stream_identifiers(&group.stream(), string_paths, out);
      }
      TokenTree::Literal(literal) if string_paths == StringPathMode::Parse => {
        if let Ok(literal_string) =
          syn::parse2::<syn::LitStr>(TokenStream::from(TokenTree::Literal(literal)))
          && let Ok(path) = syn::parse_str::<syn::Path>(&literal_string.value())
        {
          for segment in &path.segments {
            out.insert(segment.ident.to_string());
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
