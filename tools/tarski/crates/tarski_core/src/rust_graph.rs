//! Intra-crate Rust `mod` graph discovery, pure-facade folding, Tarjan cycle checks, and
//! production visibility/dependency verifiers (`rust-test-only-pub`, `rust-test-only-dep`).

mod deps;
mod scan;
mod visibility;

use std::collections::{BTreeMap, BTreeSet};

use syn::{Item, ItemMod, UseTree, Visibility};

use self::scan::{
  ModMatchMode,
  ScannedPackage,
  ScannedTarget,
  collect_package_manifests,
  find_enclosing_package_manifest,
  resolve_mod_target,
  scan_package_targets,
};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::rules::{has_cfg_test_attributes, item_is_cfg_test};
use crate::tarjan::{find_cycles, insert_undirected_pair};
use crate::vfs::RepoVfs;

#[derive(Clone, Copy)]
pub(crate) struct RustGraphChecks {
  pub(crate) mod_cycles: bool,
  pub(crate) visibility_and_deps: bool,
}

pub(crate) fn check_rust_packages(
  vfs: &RepoVfs,
  checks: RustGraphChecks,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if !checks.mod_cycles && !checks.visibility_and_deps {
    return Ok(());
  }
  for manifest_path in collect_package_manifests(vfs) {
    let Some(package) = scan_package_targets(vfs, &manifest_path)? else {
      continue;
    };
    if checks.mod_cycles {
      check_package_mod_cycles(&manifest_path, &package, None, diagnostics);
    }
    if checks.visibility_and_deps {
      visibility::check_package_visibility(vfs, &package, None, diagnostics)?;
      deps::check_package_deps(&package, diagnostics);
    }
  }
  Ok(())
}

pub(crate) fn check_rust_package_file(
  vfs: &RepoVfs,
  file_path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let is_cargo = file_path.as_str() == "Cargo.toml" || file_path.as_str().ends_with("/Cargo.toml");
  if !is_cargo && !file_path.has_extension("rs") {
    return Ok(());
  }
  let Some(manifest_path) = find_enclosing_package_manifest(vfs, file_path) else {
    return Ok(());
  };
  let package = match scan_package_targets(vfs, &manifest_path) {
    Ok(Some(package)) => package,
    Ok(None) => return Ok(()),
    Err(TarskiError::Parse { ref path, .. }) if path != file_path => return Ok(()),
    Err(error) => return Err(error),
  };
  if is_cargo {
    deps::check_package_deps(&package, diagnostics);
  } else {
    check_package_mod_cycles(&manifest_path, &package, Some(file_path), diagnostics);
    visibility::check_package_visibility(vfs, &package, Some(file_path), diagnostics)?;
  }
  Ok(())
}

pub(crate) fn collect_rust_mod_import_pairs(
  vfs: &RepoVfs,
  pairs: &mut BTreeSet<(RepoPath, RepoPath)>,
) {
  for manifest_path in collect_package_manifests(vfs) {
    if let Ok(Some(package)) = scan_package_targets(vfs, &manifest_path) {
      for target in &package.code_targets {
        let edges = build_target_mod_edges(target);
        for (from_mod, targets) in &edges {
          if let Some(from_file) = target.mod_files.get(from_mod) {
            for to_mod in targets {
              if let Some(to_file) = target.mod_files.get(to_mod) {
                insert_undirected_pair(pairs, from_file, to_file);
              }
            }
          }
        }
      }
    }
  }
}

fn check_package_mod_cycles(
  manifest_path: &RepoPath,
  package: &ScannedPackage,
  focus_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let crate_label = manifest_path.as_str().strip_suffix("/Cargo.toml").unwrap_or(".");
  let mut seen_cycles: BTreeSet<(RepoPath, Vec<String>)> = BTreeSet::new();

  for target in &package.code_targets {
    if focus_file.is_some_and(|focused| !target.mod_files.values().any(|f| f == focused)) {
      continue;
    }
    let edges = build_target_mod_edges(target);
    let mod_name_to_file: BTreeMap<String, &RepoPath> =
      target.mod_files.iter().map(|(mod_path, file)| (format_mod_path(mod_path), file)).collect();
    let nodes: Vec<String> = mod_name_to_file.keys().cloned().collect();
    let mut string_edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (from, targets) in &edges {
      let from_name = format_mod_path(from);
      let mapped: BTreeSet<String> = targets.iter().map(|t| format_mod_path(t)).collect();
      string_edges.insert(from_name, mapped);
    }
    for cycle in find_cycles(&nodes, &string_edges) {
      let anchor_file = cycle
        .first()
        .and_then(|first| mod_name_to_file.get(first).copied())
        .unwrap_or(manifest_path);
      let emit_file = match focus_file {
        None => anchor_file,
        Some(focused) => {
          let in_cycle =
            cycle.iter().any(|mod_name| mod_name_to_file.get(mod_name).copied() == Some(focused));
          if in_cycle { focused } else { continue }
        }
      };
      if seen_cycles.insert((emit_file.clone(), cycle.clone())) {
        let mut diagnostic = Diagnostic::error(
          emit_file,
          1,
          "rust-mod-cycle",
          format!("Intra-crate Rust module cycle in '{crate_label}': {}.", cycle.join(" <-> ")),
        );
        if emit_file != anchor_file {
          diagnostic = diagnostic.with_waiver_target(anchor_file);
        }
        diagnostics.push(diagnostic);
      }
    }
  }
}

fn build_target_mod_edges(target: &ScannedTarget) -> BTreeMap<Vec<String>, BTreeSet<Vec<String>>> {
  let known_mods: BTreeSet<Vec<String>> = target.mod_files.keys().cloned().collect();
  let mut edges = BTreeMap::new();
  for (mod_path, parsed) in &target.asts {
    let targets = collect_mod_dependencies(mod_path, &parsed.items, &known_mods);
    edges.insert(mod_path.clone(), targets);
  }
  edges
}

fn format_mod_path(segments: &[String]) -> String {
  if segments.is_empty() { "crate".to_owned() } else { format!("crate::{}", segments.join("::")) }
}

fn collect_mod_dependencies(
  current_mod: &[String],
  items: &[Item],
  known_mods: &BTreeSet<Vec<String>>,
) -> BTreeSet<Vec<String>> {
  let facade_children = find_pure_facade_children(items);
  let mut deps = BTreeSet::new();
  for item in items {
    match item {
      Item::Mod(item_mod)
        if !has_cfg_test_attributes(&item_mod.attrs) && item_mod.content.is_none() =>
      {
        let name = item_mod.ident.to_string();
        if !facade_children.contains(&name) {
          let mut child = current_mod.to_vec();
          child.push(name);
          if known_mods.contains(&child) {
            deps.insert(child);
          }
        }
      }
      Item::Use(item_use) if !has_cfg_test_attributes(&item_use.attrs) => {
        if is_pure_self_reexport(item_use, &facade_children) {
          continue;
        }
        let mut prefixes = Vec::new();
        collect_use_path_prefixes(&item_use.tree, &mut Vec::new(), &mut prefixes);
        for segments in prefixes {
          if let Some(target) =
            resolve_mod_target(current_mod, &segments, known_mods, ModMatchMode::LongestPrefix)
            && target != current_mod
          {
            deps.insert(target);
          }
        }
      }
      _ => {}
    }
  }

  let mut path_visitor = AstPathModCollector { current_mod, known_mods, deps: &mut deps };
  for item in items {
    if !item_is_cfg_test(item) && !matches!(item, Item::Use(_) | Item::Mod(_)) {
      syn::visit::Visit::visit_item(&mut path_visitor, item);
    }
  }
  deps
}

struct AstPathModCollector<'a> {
  current_mod: &'a [String],
  known_mods: &'a BTreeSet<Vec<String>>,
  deps: &'a mut BTreeSet<Vec<String>>,
}

impl<'ast> syn::visit::Visit<'ast> for AstPathModCollector<'_> {
  fn visit_item_mod(&mut self, node: &'ast ItemMod) {
    if !has_cfg_test_attributes(&node.attrs) {
      syn::visit::visit_item_mod(self, node);
    }
  }

  fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
    if !has_cfg_test_attributes(&node.attrs) {
      syn::visit::visit_item_fn(self, node);
    }
  }

  fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
    if !has_cfg_test_attributes(&node.attrs) {
      syn::visit::visit_impl_item_fn(self, node);
    }
  }

  fn visit_path(&mut self, node: &'ast syn::Path) {
    let segments: Vec<String> = node.segments.iter().map(|s| s.ident.to_string()).collect();
    if segments.len() >= 2
      && let Some(target) = resolve_mod_target(
        self.current_mod,
        &segments,
        self.known_mods,
        ModMatchMode::LongestPrefix,
      )
      && target != self.current_mod
    {
      self.deps.insert(target);
    }
    syn::visit::visit_path(self, node);
  }
}

fn find_pure_facade_children(items: &[Item]) -> BTreeSet<String> {
  let has_code_items = items
    .iter()
    .any(|item| !item_is_cfg_test(item) && !matches!(item, Item::Mod(_) | Item::Use(_)));
  if has_code_items {
    return BTreeSet::new();
  }
  let mut reexported = BTreeSet::new();
  for item in items {
    if let Item::Use(item_use) = item
      && !has_cfg_test_attributes(&item_use.attrs)
      && !matches!(item_use.vis, Visibility::Inherited)
      && let Some(children) = extract_self_reexport_children(&item_use.tree)
    {
      reexported.extend(children);
    }
  }
  reexported
}

fn is_pure_self_reexport(item_use: &syn::ItemUse, facade_children: &BTreeSet<String>) -> bool {
  !matches!(item_use.vis, Visibility::Inherited)
    && extract_self_reexport_children(&item_use.tree).is_some_and(|children| {
      !children.is_empty() && children.iter().all(|child| facade_children.contains(child))
    })
}

fn extract_self_reexport_children(tree: &UseTree) -> Option<BTreeSet<String>> {
  let UseTree::Path(p1) = tree else {
    return None;
  };
  if p1.ident != "self" {
    return None;
  }
  let mut children = BTreeSet::new();
  collect_use_child_heads(&p1.tree, &mut children).then_some(children)
}

fn collect_use_child_heads(tree: &UseTree, children: &mut BTreeSet<String>) -> bool {
  match tree {
    UseTree::Path(p) => {
      children.insert(p.ident.to_string());
      true
    }
    UseTree::Name(n) => {
      children.insert(n.ident.to_string());
      true
    }
    UseTree::Rename(r) => {
      children.insert(r.ident.to_string());
      true
    }
    UseTree::Group(g) => {
      !g.items.is_empty() && g.items.iter().all(|sub| collect_use_child_heads(sub, children))
    }
    UseTree::Glob(_) => false,
  }
}

fn collect_use_path_prefixes(
  tree: &UseTree,
  current: &mut Vec<String>,
  out: &mut Vec<Vec<String>>,
) {
  match tree {
    UseTree::Path(p) => {
      current.push(p.ident.to_string());
      collect_use_path_prefixes(&p.tree, current, out);
      current.pop();
    }
    UseTree::Name(n) => {
      current.push(n.ident.to_string());
      out.push(current.clone());
      current.pop();
    }
    UseTree::Rename(r) => {
      current.push(r.ident.to_string());
      out.push(current.clone());
      current.pop();
    }
    UseTree::Glob(_) => out.push(current.clone()),
    UseTree::Group(g) => {
      for child in &g.items {
        collect_use_path_prefixes(child, current, out);
      }
    }
  }
}

#[cfg(test)]
#[path = "rust_graph_test.rs"]
mod tests;
