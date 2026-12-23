//! `rust-test-only-pub`: flags top-level `pub(crate)` / `pub(super)` Rust items with zero
//! production callers in sibling/other modules and zero transitive visibility exposure.

use std::collections::{BTreeMap, BTreeSet};

use syn::visit::Visit;
use syn::{Fields, ImplItem, Item, Type, UseTree, Visibility};

use super::scan::{ScannedPackage, ScannedTarget, span_to_byte_span};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::rules::text_fix::LineIndex;
use crate::rules::{has_cfg_test_attributes, item_is_cfg_test};
use crate::vfs::RepoVfs;

pub(super) fn check_package_visibility(
  vfs: &RepoVfs,
  package: &ScannedPackage,
  only_path: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  for target in &package.code_targets {
    check_target_visibility(vfs, target, only_path, diagnostics)?;
  }
  Ok(())
}

struct RestrictedCandidate {
  name: String,
  visibility_label: &'static str,
  span: proc_macro2::Span,
}

struct OtherFileIdentifiers<'a> {
  counts: &'a BTreeMap<&'a str, usize>,
  self_identifiers: Option<&'a BTreeSet<String>>,
}

impl OtherFileIdentifiers<'_> {
  fn contains(&self, name: &str) -> bool {
    let total = self.counts.get(name).copied().unwrap_or(0);
    let in_self = usize::from(self.self_identifiers.is_some_and(|s| s.contains(name)));
    total > in_self
  }
}

fn check_target_visibility(
  vfs: &RepoVfs,
  target: &ScannedTarget,
  only_path: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if let Some(want) = only_path
    && !target.prod_identifiers_by_file.contains_key(want)
  {
    return Ok(());
  }

  let mut identifier_counts: Option<BTreeMap<&str, usize>> = None;
  for (mod_path, parsed) in &target.asts {
    let Some(path) = target.mod_files.get(mod_path) else {
      continue;
    };
    if only_path.is_some_and(|want| want != path) {
      continue;
    }
    if target.glob_reexport_targets.contains(mod_path) {
      continue;
    }
    let candidates = collect_restricted_top_level_items(&parsed.items);
    if candidates.is_empty() {
      continue;
    }
    let counts = identifier_counts.get_or_insert_with(|| build_identifier_file_counts(target));
    let other_prod_identifiers =
      OtherFileIdentifiers { counts, self_identifiers: target.prod_identifiers_by_file.get(path) };
    let live_names = compute_live_visible_names(&parsed.items, &other_prod_identifiers);
    let source = vfs.read_utf8(path)?;
    let lines = LineIndex::new(source);

    for candidate in candidates {
      if live_names.contains(&candidate.name) {
        continue;
      }
      let (line, byte_span) = span_to_byte_span(source, &lines, candidate.span)
        .map_or((1, None), |(line_no, span)| (line_no, Some(span)));
      let mut diagnostic = Diagnostic::error(
        path,
        line,
        "rust-test-only-pub",
        format!(
          "`{}` item `{}` has zero production callers outside `{path}`; tighten its visibility to private or move test helpers into `#[cfg(test)]`.",
          candidate.visibility_label, candidate.name
        ),
      );
      if let Some(span) = byte_span {
        diagnostic = diagnostic.with_span(span);
      }
      diagnostics.push(diagnostic);
    }
  }
  Ok(())
}

fn build_identifier_file_counts(target: &ScannedTarget) -> BTreeMap<&str, usize> {
  let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
  for identifiers in target.prod_identifiers_by_file.values() {
    for identifier in identifiers {
      *counts.entry(identifier.as_str()).or_insert(0) += 1;
    }
  }
  counts
}

fn collect_restricted_top_level_items(items: &[Item]) -> Vec<RestrictedCandidate> {
  let mut out = Vec::new();
  for item in items {
    if item_is_cfg_test(item) {
      continue;
    }
    if let Item::Use(item_use) = item {
      if let Some(visibility_label) = restricted_crate_or_super_label(&item_use.vis) {
        let mut names = Vec::new();
        collect_use_exported_names(&item_use.tree, &mut names);
        for (name, span) in names {
          out.push(RestrictedCandidate { name, visibility_label, span });
        }
      }
      continue;
    }
    if let Some((visibility, identifier)) = top_level_named_item_visibility_and_identifier(item)
      && let Some(visibility_label) = restricted_crate_or_super_label(visibility)
    {
      out.push(RestrictedCandidate {
        name: identifier.to_string(),
        visibility_label,
        span: identifier.span(),
      });
    }
  }
  out
}

fn compute_live_visible_names(
  items: &[Item],
  other_prod_identifiers: &OtherFileIdentifiers<'_>,
) -> BTreeSet<String> {
  let local_types = collect_local_type_names(items);
  let mut live: BTreeSet<String> = BTreeSet::new();
  for item in items {
    if item_is_cfg_test(item) {
      continue;
    }
    if let Item::Use(item_use) = item {
      if !matches!(item_use.vis, Visibility::Inherited) {
        let mut names = Vec::new();
        collect_use_exported_names(&item_use.tree, &mut names);
        for (name, _) in names {
          if matches!(item_use.vis, Visibility::Public(_)) || other_prod_identifiers.contains(&name)
          {
            live.insert(name);
          }
        }
      }
      continue;
    }
    if let Some((visibility, identifier)) = top_level_named_item_visibility_and_identifier(item) {
      let name = identifier.to_string();
      if matches!(visibility, Visibility::Public(_)) || other_prod_identifiers.contains(&name) {
        live.insert(name);
      }
    }
  }

  let mut exposed = BTreeSet::new();
  loop {
    let before = live.len();
    exposed.clear();
    for item in items {
      if item_is_cfg_test(item) {
        continue;
      }
      collect_item_exposed_identifiers(
        item,
        &live,
        &local_types,
        other_prod_identifiers,
        &mut exposed,
      );
    }
    for identifier in &exposed {
      live.insert(identifier.clone());
    }
    if live.len() == before {
      break;
    }
  }
  live
}

fn collect_local_type_names(items: &[Item]) -> BTreeSet<String> {
  let mut types = BTreeSet::new();
  for item in items {
    if item_is_cfg_test(item) {
      continue;
    }
    let identifier = match item {
      Item::Struct(i) => Some(&i.ident),
      Item::Enum(i) => Some(&i.ident),
      Item::Union(i) => Some(&i.ident),
      Item::Type(i) => Some(&i.ident),
      _ => None,
    };
    if let Some(id) = identifier {
      types.insert(id.to_string());
    }
  }
  types
}

fn collect_item_exposed_identifiers(
  item: &Item,
  live: &BTreeSet<String>,
  local_types: &BTreeSet<String>,
  other_prod_identifiers: &OtherFileIdentifiers<'_>,
  out: &mut BTreeSet<String>,
) {
  let mut collector = SignatureIdentifierCollector { identifiers: out };
  match item {
    Item::Fn(i) if live.contains(&i.sig.ident.to_string()) => {
      collector.visit_signature(&i.sig);
    }
    Item::Struct(i) if live.contains(&i.ident.to_string()) => {
      collector.visit_generics(&i.generics);
      collect_visible_fields(&i.fields, &mut collector);
    }
    Item::Union(i) if live.contains(&i.ident.to_string()) => {
      collector.visit_generics(&i.generics);
      for field in &i.fields.named {
        if !matches!(field.vis, Visibility::Inherited) {
          collector.visit_type(&field.ty);
        }
      }
    }
    Item::Enum(i) if live.contains(&i.ident.to_string()) => {
      collector.visit_generics(&i.generics);
      for variant in &i.variants {
        for field in &variant.fields {
          collector.visit_type(&field.ty);
        }
      }
    }
    Item::Trait(i) if live.contains(&i.ident.to_string()) => {
      collector.visit_generics(&i.generics);
      for bound in &i.supertraits {
        collector.visit_type_param_bound(bound);
      }
      for ti in &i.items {
        collector.visit_trait_item(ti);
      }
    }
    Item::Type(i) if live.contains(&i.ident.to_string()) => {
      collector.visit_generics(&i.generics);
      collector.visit_type(&i.ty);
    }
    Item::Const(i) if live.contains(&i.ident.to_string()) => {
      collector.visit_type(&i.ty);
    }
    Item::Static(i) if live.contains(&i.ident.to_string()) => {
      collector.visit_type(&i.ty);
    }
    Item::Use(i) if !matches!(i.vis, Visibility::Inherited) => {
      collect_live_use_target_identifiers(&i.tree, live, collector.identifiers);
    }
    Item::Impl(i) => {
      collect_impl_exposed_identifiers(
        i,
        live,
        local_types,
        other_prod_identifiers,
        &mut collector,
      );
    }
    _ => {}
  }
}

fn collect_impl_exposed_identifiers(
  item_impl: &syn::ItemImpl,
  live: &BTreeSet<String>,
  local_types: &BTreeSet<String>,
  other_prod_identifiers: &OtherFileIdentifiers<'_>,
  collector: &mut SignatureIdentifierCollector<'_>,
) {
  let self_identifier = impl_self_type_identifier(&item_impl.self_ty);
  let self_live = self_identifier.as_ref().is_some_and(|name| live.contains(name));
  let is_local_self = self_identifier.as_ref().is_some_and(|name| local_types.contains(name));
  if is_local_self && !self_live {
    return;
  }
  let is_trait_impl = item_impl.trait_.is_some();
  let trait_live = item_impl.trait_.as_ref().is_some_and(|(path, _)| {
    path.segments.last().is_some_and(|segment| live.contains(&segment.ident.to_string()))
  });
  let impl_live = if is_trait_impl { self_live || trait_live } else { self_live };
  let mut any_live_item = false;
  for impl_item in &item_impl.items {
    if collect_impl_item_exposed_identifiers(
      impl_item,
      (impl_live, is_trait_impl),
      other_prod_identifiers,
      collector,
    ) {
      any_live_item = true;
    }
  }
  if (is_trait_impl && impl_live) || (!is_trait_impl && any_live_item) {
    collector.visit_generics(&item_impl.generics);
    collector.visit_type(&item_impl.self_ty);
    if let Some((ref path, _)) = item_impl.trait_ {
      collector.visit_path(path);
    }
  }
}

fn collect_impl_item_exposed_identifiers(
  impl_item: &ImplItem,
  context: (bool, bool),
  other_prod_identifiers: &OtherFileIdentifiers<'_>,
  collector: &mut SignatureIdentifierCollector<'_>,
) -> bool {
  let (impl_live, is_trait_impl) = context;
  match impl_item {
    ImplItem::Fn(f) if !has_cfg_test_attributes(&f.attrs) => {
      let visible = is_trait_impl || !matches!(f.vis, Visibility::Inherited);
      let live_fn = (impl_live && visible)
        || (matches!(f.vis, Visibility::Restricted(_))
          && other_prod_identifiers.contains(&f.sig.ident.to_string()));
      if live_fn {
        collector.visit_signature(&f.sig);
      }
      live_fn
    }
    ImplItem::Const(c) if !has_cfg_test_attributes(&c.attrs) => {
      let visible = is_trait_impl || !matches!(c.vis, Visibility::Inherited);
      let live_const = (impl_live && visible)
        || (matches!(c.vis, Visibility::Restricted(_))
          && other_prod_identifiers.contains(&c.ident.to_string()));
      if live_const {
        collector.visit_type(&c.ty);
      }
      live_const
    }
    ImplItem::Type(t) if !has_cfg_test_attributes(&t.attrs) => {
      let visible = is_trait_impl || !matches!(t.vis, Visibility::Inherited);
      let live_type = impl_live && visible;
      if live_type {
        collector.visit_generics(&t.generics);
        collector.visit_type(&t.ty);
      }
      live_type
    }
    _ => false,
  }
}

fn collect_visible_fields(fields: &Fields, collector: &mut SignatureIdentifierCollector<'_>) {
  match fields {
    Fields::Named(named) => {
      for field in &named.named {
        if !matches!(field.vis, Visibility::Inherited) {
          collector.visit_type(&field.ty);
        }
      }
    }
    Fields::Unnamed(unnamed) => {
      for field in &unnamed.unnamed {
        if !matches!(field.vis, Visibility::Inherited) {
          collector.visit_type(&field.ty);
        }
      }
    }
    Fields::Unit => {}
  }
}

fn impl_self_type_identifier(rust_type: &Type) -> Option<String> {
  match rust_type {
    Type::Path(tp) => tp.path.segments.last().map(|segment| segment.ident.to_string()),
    Type::Reference(tr) => impl_self_type_identifier(&tr.elem),
    Type::Group(tg) => impl_self_type_identifier(&tg.elem),
    _ => None,
  }
}

fn collect_use_exported_names(tree: &UseTree, out: &mut Vec<(String, proc_macro2::Span)>) {
  match tree {
    UseTree::Path(p) => collect_use_exported_names(&p.tree, out),
    UseTree::Name(n) => {
      if n.ident != "self" {
        out.push((n.ident.to_string(), n.ident.span()));
      }
    }
    UseTree::Rename(r) => {
      if r.rename != "_" {
        out.push((r.rename.to_string(), r.rename.span()));
      }
    }
    UseTree::Group(g) => {
      for child in &g.items {
        collect_use_exported_names(child, out);
      }
    }
    UseTree::Glob(_) => {}
  }
}

fn collect_live_use_target_identifiers(
  tree: &UseTree,
  live: &BTreeSet<String>,
  out: &mut BTreeSet<String>,
) {
  match tree {
    UseTree::Path(p) => collect_live_use_target_identifiers(&p.tree, live, out),
    UseTree::Rename(r) => {
      let exported = r.rename.to_string();
      if exported != "_" && live.contains(&exported) {
        out.insert(r.ident.to_string());
      }
    }
    UseTree::Group(g) => {
      for child in &g.items {
        collect_live_use_target_identifiers(child, live, out);
      }
    }
    UseTree::Name(_) | UseTree::Glob(_) => {}
  }
}

fn restricted_crate_or_super_label(visibility: &Visibility) -> Option<&'static str> {
  let Visibility::Restricted(r) = visibility else {
    return None;
  };
  if r.path.is_ident("crate") {
    Some("pub(crate)")
  } else if r.path.is_ident("super") {
    Some("pub(super)")
  } else {
    None
  }
}

const fn top_level_named_item_visibility_and_identifier(
  item: &Item,
) -> Option<(&Visibility, &syn::Ident)> {
  match item {
    Item::Const(i) => Some((&i.vis, &i.ident)),
    Item::Enum(i) => Some((&i.vis, &i.ident)),
    Item::Fn(i) => Some((&i.vis, &i.sig.ident)),
    Item::Mod(i) => Some((&i.vis, &i.ident)),
    Item::Static(i) => Some((&i.vis, &i.ident)),
    Item::Struct(i) => Some((&i.vis, &i.ident)),
    Item::Trait(i) => Some((&i.vis, &i.ident)),
    Item::TraitAlias(i) => Some((&i.vis, &i.ident)),
    Item::Type(i) => Some((&i.vis, &i.ident)),
    Item::Union(i) => Some((&i.vis, &i.ident)),
    _ => None,
  }
}

struct SignatureIdentifierCollector<'a> {
  identifiers: &'a mut BTreeSet<String>,
}

impl<'ast> Visit<'ast> for SignatureIdentifierCollector<'_> {
  fn visit_block(&mut self, _node: &'ast syn::Block) {}

  fn visit_path(&mut self, node: &'ast syn::Path) {
    for segment in &node.segments {
      self.identifiers.insert(segment.ident.to_string());
    }
    syn::visit::visit_path(self, node);
  }
}

#[cfg(test)]
#[path = "visibility_test.rs"]
mod tests;
