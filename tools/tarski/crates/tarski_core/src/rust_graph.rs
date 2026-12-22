//! Intra-crate Rust `mod` graph discovery, pure-facade folding, Tarjan cycle checks, and
//! production visibility/dependency verifiers (`rust-test-only-pub`, `rust-test-only-dep`).

mod deps;
mod scan;
mod visibility;

use std::collections::{BTreeMap, BTreeSet};

use syn::{Item, ItemMod, UseTree, Visibility};

use self::scan::{
  ModMatchMode,
  ScannedTarget,
  collect_package_manifests,
  find_enclosing_package_manifest,
  resolve_mod_target,
  scan_package_targets,
};
use crate::config::has_ext;
use crate::diagnostics::{Diagnostic, LintError, RepoPath};
use crate::rules::{has_cfg_test_attrs, item_is_cfg_test};
use crate::tarjan::{find_cycles, insert_undirected_pair};
use crate::vfs::RepoVfs;

pub(crate) fn check_rust_intra_crate_mod_cycles(
  vfs: &RepoVfs,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  for manifest_rel in collect_package_manifests(vfs) {
    let Some(pkg) = scan_package_targets(vfs, &manifest_rel)? else {
      continue;
    };
    let crate_label = manifest_rel.as_str().strip_suffix("/Cargo.toml").unwrap_or(".");
    let mut seen_cycles: BTreeSet<(RepoPath, Vec<String>)> = BTreeSet::new();

    for target in &pkg.code_targets {
      let edges = build_target_mod_edges(target);
      let nodes: Vec<String> = target.mod_files.keys().map(|p| format_mod_path(p)).collect();
      let mut string_edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
      for (from, targets) in &edges {
        let from_name = format_mod_path(from);
        let mapped: BTreeSet<String> = targets.iter().map(|t| format_mod_path(t)).collect();
        string_edges.insert(from_name, mapped);
      }
      for cycle in find_cycles(&nodes, &string_edges) {
        let anchor_file = cycle
          .first()
          .and_then(|first| {
            target
              .mod_files
              .iter()
              .find(|(k, _)| &format_mod_path(k) == first)
              .map(|(_, v)| v.clone())
          })
          .unwrap_or_else(|| manifest_rel.clone());
        if seen_cycles.insert((anchor_file.clone(), cycle.clone())) {
          diags.push(Diagnostic::error(
            &anchor_file,
            1,
            "rust-mod-cycle",
            format!("Intra-crate Rust module cycle in '{crate_label}': {}.", cycle.join(" <-> ")),
          ));
        }
      }
    }
  }
  Ok(())
}

pub(crate) fn check_rust_crate_visibility_and_deps(
  vfs: &RepoVfs,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  for manifest_rel in collect_package_manifests(vfs) {
    let Some(pkg) = scan_package_targets(vfs, &manifest_rel)? else {
      continue;
    };
    visibility::check_package_visibility(vfs, &pkg, None, diags)?;
    deps::check_package_deps(&pkg, diags);
  }
  Ok(())
}

pub(crate) fn check_rust_crate_visibility_and_deps_file(
  vfs: &RepoVfs,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let is_cargo = rel.as_str() == "Cargo.toml" || rel.as_str().ends_with("/Cargo.toml");
  if !is_cargo && !has_ext(rel.as_str(), "rs") {
    return Ok(());
  }
  let Some(manifest_rel) = find_enclosing_package_manifest(vfs, rel) else {
    return Ok(());
  };
  let Some(pkg) = scan_package_targets(vfs, &manifest_rel)? else {
    return Ok(());
  };
  if is_cargo {
    deps::check_package_deps(&pkg, diags);
  } else {
    visibility::check_package_visibility(vfs, &pkg, Some(rel), diags)?;
  }
  Ok(())
}

pub(crate) fn collect_rust_mod_import_pairs(vfs: &RepoVfs, pairs: &mut BTreeSet<(String, String)>) {
  for manifest_rel in collect_package_manifests(vfs) {
    if let Ok(Some(pkg)) = scan_package_targets(vfs, &manifest_rel) {
      for target in &pkg.code_targets {
        let edges = build_target_mod_edges(target);
        for (from_mod, targets) in &edges {
          if let Some(from_file) = target.mod_files.get(from_mod) {
            for to_mod in targets {
              if let Some(to_file) = target.mod_files.get(to_mod) {
                insert_undirected_pair(pairs, from_file.as_str(), to_file.as_str());
              }
            }
          }
        }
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
  cur_mod: &[String],
  items: &[Item],
  known_mods: &BTreeSet<Vec<String>>,
) -> BTreeSet<Vec<String>> {
  let facade_children = find_pure_facade_children(items);
  let mut deps = BTreeSet::new();
  for item in items {
    match item {
      Item::Mod(item_mod) if !has_cfg_test_attrs(&item_mod.attrs) && item_mod.content.is_none() => {
        let name = item_mod.ident.to_string();
        if !facade_children.contains(&name) {
          let mut child = cur_mod.to_vec();
          child.push(name);
          if known_mods.contains(&child) {
            deps.insert(child);
          }
        }
      }
      Item::Use(item_use) if !has_cfg_test_attrs(&item_use.attrs) => {
        if is_pure_self_reexport(item_use, &facade_children) {
          continue;
        }
        let mut prefixes = Vec::new();
        collect_use_path_prefixes(&item_use.tree, &mut Vec::new(), &mut prefixes);
        for segments in prefixes {
          if let Some(target) =
            resolve_mod_target(cur_mod, &segments, known_mods, ModMatchMode::LongestPrefix)
            && target != cur_mod
          {
            deps.insert(target);
          }
        }
      }
      _ => {}
    }
  }

  let mut path_visitor = AstPathModCollector { cur_mod, known_mods, deps: &mut deps };
  for item in items {
    if !item_is_cfg_test(item) && !matches!(item, Item::Use(_) | Item::Mod(_)) {
      syn::visit::Visit::visit_item(&mut path_visitor, item);
    }
  }
  deps
}

struct AstPathModCollector<'a> {
  cur_mod: &'a [String],
  known_mods: &'a BTreeSet<Vec<String>>,
  deps: &'a mut BTreeSet<Vec<String>>,
}

impl<'ast> syn::visit::Visit<'ast> for AstPathModCollector<'_> {
  fn visit_item_mod(&mut self, node: &'ast ItemMod) {
    if !has_cfg_test_attrs(&node.attrs) {
      syn::visit::visit_item_mod(self, node);
    }
  }

  fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
    if !has_cfg_test_attrs(&node.attrs) {
      syn::visit::visit_item_fn(self, node);
    }
  }

  fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
    if !has_cfg_test_attrs(&node.attrs) {
      syn::visit::visit_impl_item_fn(self, node);
    }
  }

  fn visit_path(&mut self, node: &'ast syn::Path) {
    let segments: Vec<String> = node.segments.iter().map(|s| s.ident.to_string()).collect();
    if segments.len() >= 2
      && let Some(target) =
        resolve_mod_target(self.cur_mod, &segments, self.known_mods, ModMatchMode::LongestPrefix)
      && target != self.cur_mod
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
      && !has_cfg_test_attrs(&item_use.attrs)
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

fn collect_use_path_prefixes(tree: &UseTree, cur: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
  match tree {
    UseTree::Path(p) => {
      cur.push(p.ident.to_string());
      collect_use_path_prefixes(&p.tree, cur, out);
      cur.pop();
    }
    UseTree::Name(n) => {
      cur.push(n.ident.to_string());
      out.push(cur.clone());
      cur.pop();
    }
    UseTree::Rename(r) => {
      cur.push(r.ident.to_string());
      out.push(cur.clone());
      cur.pop();
    }
    UseTree::Glob(_) => out.push(cur.clone()),
    UseTree::Group(g) => {
      for child in &g.items {
        collect_use_path_prefixes(child, cur, out);
      }
    }
  }
}

#[cfg(test)]
#[path = "rust_graph_test.rs"]
mod tests;
