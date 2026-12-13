//! Intra-crate Rust `mod` graph discovery, pure-facade folding, and Tarjan cycle checks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use syn::{Item, ItemMod, UseTree, Visibility};

use crate::config::{Diagnostic, LintError, normalize_rel_path, resolve_posix_join};
use crate::hygiene::{has_cfg_test_attrs, item_is_cfg_test};
use crate::repo_io::read_utf8;
use crate::tarjan::{find_cycles, insert_undirected_pair};

pub(super) fn check_rust_intra_crate_mod_cycles(
  repo_root: &Path,
  files: &[String],
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  for graph in collect_rust_crates(repo_root, files)? {
    let nodes: Vec<String> = graph.mod_files.keys().map(|p| format_mod_path(p)).collect();
    let mut string_edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (from, targets) in &graph.edges {
      let from_name = format_mod_path(from);
      let mapped: BTreeSet<String> = targets.iter().map(|t| format_mod_path(t)).collect();
      string_edges.insert(from_name, mapped);
    }
    for cycle in find_cycles(&nodes, &string_edges) {
      let anchor_file = cycle
        .first()
        .and_then(|first| {
          graph.mod_files.iter().find(|(k, _)| &format_mod_path(k) == first).map(|(_, v)| v.clone())
        })
        .unwrap_or_else(|| format!("{}/Cargo.toml", graph.crate_dir));
      diags.push(Diagnostic::error(
        anchor_file,
        1,
        "rust-mod-cycle",
        format!("Intra-crate Rust module cycle in '{}': {}.", graph.crate_dir, cycle.join(" <-> ")),
      ));
    }
  }
  Ok(())
}

pub(super) fn collect_rust_mod_import_pairs(
  repo_root: &Path,
  files: &[String],
  pairs: &mut BTreeSet<(String, String)>,
) {
  if let Ok(crates) = collect_rust_crates(repo_root, files) {
    for crate_graph in crates {
      for (from_mod, targets) in &crate_graph.edges {
        if let Some(from_file) = crate_graph.mod_files.get(from_mod) {
          for to_mod in targets {
            if let Some(to_file) = crate_graph.mod_files.get(to_mod) {
              insert_undirected_pair(pairs, from_file, to_file);
            }
          }
        }
      }
    }
  }
}

struct RustCrateModGraph {
  crate_dir: String,
  mod_files: BTreeMap<Vec<String>, String>,
  edges: BTreeMap<Vec<String>, BTreeSet<Vec<String>>>,
}

fn format_mod_path(segments: &[String]) -> String {
  if segments.is_empty() { "crate".to_owned() } else { format!("crate::{}", segments.join("::")) }
}

fn collect_rust_crates(
  repo_root: &Path,
  files: &[String],
) -> Result<Vec<RustCrateModGraph>, LintError> {
  let file_set: BTreeSet<&str> = files.iter().map(String::as_str).collect();
  let mut graphs = Vec::new();
  for rel in files {
    if let Some(crate_dir) = rel.strip_suffix("/Cargo.toml") {
      let lib_root = format!("{crate_dir}/src/lib.rs");
      let bin_root = format!("{crate_dir}/src/main.rs");
      let entry = if file_set.contains(lib_root.as_str()) {
        Some(lib_root)
      } else if file_set.contains(bin_root.as_str()) {
        Some(bin_root)
      } else {
        None
      };
      if let Some(root_file) = entry {
        graphs.push(build_crate_mod_graph(repo_root, crate_dir, &root_file)?);
      }
    }
  }
  Ok(graphs)
}

fn build_crate_mod_graph(
  repo_root: &Path,
  crate_dir: &str,
  root_file: &str,
) -> Result<RustCrateModGraph, LintError> {
  let mut mod_files = BTreeMap::new();
  let mut asts = BTreeMap::new();
  discover_mod_tree(repo_root, &Vec::new(), root_file, &mut mod_files, &mut asts)?;

  let known_mods: BTreeSet<Vec<String>> = mod_files.keys().cloned().collect();
  let mut edges: BTreeMap<Vec<String>, BTreeSet<Vec<String>>> = BTreeMap::new();
  for (mod_path, parsed) in &asts {
    let targets = collect_mod_dependencies(mod_path, &parsed.items, &known_mods);
    edges.insert(mod_path.clone(), targets);
  }
  Ok(RustCrateModGraph { crate_dir: crate_dir.to_owned(), mod_files, edges })
}

fn discover_mod_tree(
  repo_root: &Path,
  mod_path: &[String],
  rel_file: &str,
  mod_files: &mut BTreeMap<Vec<String>, String>,
  asts: &mut BTreeMap<Vec<String>, syn::File>,
) -> Result<(), LintError> {
  let full = repo_root.join(rel_file);
  if !full.is_file() {
    return Ok(());
  }
  let raw = read_utf8(&full)?;
  let Ok(parsed) = syn::parse_file(&raw) else {
    return Ok(());
  };
  mod_files.insert(mod_path.to_vec(), rel_file.to_owned());

  for item in &parsed.items {
    if let Item::Mod(item_mod) = item
      && !has_cfg_test_attrs(&item_mod.attrs)
      && item_mod.content.is_none()
    {
      let mut child_mod_path = mod_path.to_vec();
      child_mod_path.push(item_mod.ident.to_string());
      if let Some(child_rel) = resolve_child_mod_file(repo_root, rel_file, item_mod) {
        discover_mod_tree(repo_root, &child_mod_path, &child_rel, mod_files, asts)?;
      }
    }
  }
  asts.insert(mod_path.to_vec(), parsed);
  Ok(())
}

fn resolve_child_mod_file(
  repo_root: &Path,
  parent_rel: &str,
  item_mod: &ItemMod,
) -> Option<String> {
  let parent_dir = Path::new(parent_rel)
    .parent()
    .map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
  for attr in &item_mod.attrs {
    if attr.path().is_ident("path")
      && let Ok(nv) = attr.meta.require_name_value()
      && let syn::Expr::Lit(el) = &nv.value
      && let syn::Lit::Str(s) = &el.lit
    {
      let candidate = resolve_posix_join(&parent_dir, &s.value());
      return repo_root.join(&candidate).is_file().then_some(candidate);
    }
  }
  let child = item_mod.ident.to_string();
  let stem = Path::new(parent_rel).file_stem().and_then(|s| s.to_str()).unwrap_or_default();
  let search_dir =
    if matches!(stem, "lib" | "main") { parent_dir } else { format!("{parent_dir}/{stem}") };
  let direct = format!("{search_dir}/{child}.rs");
  repo_root.join(&direct).is_file().then_some(direct)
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
          if let Some(target) = resolve_mod_target(cur_mod, &segments, known_mods)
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
      && let Some(target) = resolve_mod_target(self.cur_mod, &segments, self.known_mods)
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

fn resolve_mod_target(
  cur_mod: &[String],
  segments: &[String],
  known_mods: &BTreeSet<Vec<String>>,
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
