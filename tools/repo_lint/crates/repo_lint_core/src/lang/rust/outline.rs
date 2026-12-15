//! Rust 3-tier Public-First, same-receiver Call-DAG Stepdown, `use` prefix, and `#[derive]` checks.

use std::collections::BTreeSet;

use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{
  Expr,
  ExprCall,
  ExprMethodCall,
  ExprPath,
  ImplItem,
  ImplItemFn,
  Item,
  ItemImpl,
  ItemMod,
  ReturnType,
  Type,
  TypePath,
  UseTree,
  Visibility,
};

use super::attrs::check_rust_item_attributes;
use super::docs::check_inner_doc_symbols;
use crate::diagnostics::Diagnostic;
use crate::rules::has_cfg_test_attrs;
use crate::rules::ordering::{BandEntry, check_monotonic_bands};
use crate::rules::stepdown::{StepdownNode, check_tiered_call_dag_stepdown};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum VisTier {
  Public = 0,
  CrateRestricted = 1,
  Private = 2,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum ImplSubTier {
  PrimaryNew = 0,
  OtherConstructor = 1,
  Regular = 2,
}

pub(super) fn check_rust_outline(
  rel: &str,
  parsed: &syn::File,
  external_crates: Option<&BTreeSet<String>>,
  diags: &mut Vec<Diagnostic>,
) {
  check_rust_item_attributes(rel, parsed, diags);
  check_import_band_use_prefixes_and_tail_tests(rel, &parsed.items, external_crates, diags);
  check_free_functions(rel, &parsed.items, diags);
  for item in &parsed.items {
    if let Item::Impl(item_impl) = item
      && item_impl.trait_.is_none()
      && !has_cfg_test_attrs(&item_impl.attrs)
    {
      check_inherent_impl(rel, item_impl, diags);
    }
  }
  check_inner_doc_symbols(rel, parsed, diags);
}

struct FnEntry<'a> {
  name: String,
  tier: VisTier,
  sub: ImplSubTier,
  line: usize,
  block: &'a syn::Block,
}

fn check_import_band_use_prefixes_and_tail_tests(
  rel: &str,
  items: &[Item],
  external_crates: Option<&BTreeSet<String>>,
  diags: &mut Vec<Diagnostic>,
) {
  let mut seen_declaration = false;
  let mut prev_mod: Option<(VisTier, String, usize)> = None;
  for (idx, item) in items.iter().enumerate() {
    match item {
      Item::Mod(item_mod) if is_cfg_test_mod(item_mod) => {
        let has_non_test_after =
          items[idx + 1..].iter().any(|later| !matches!(later, Item::Mod(m) if is_cfg_test_mod(m)));
        if has_non_test_after {
          diags.push(Diagnostic::error(
            rel,
            item_mod.ident.span().start().line,
            "rust-tail-tests",
            "`#[cfg(test)] mod` declarations must stay in a contiguous tail band at the end of the file.",
          ));
        }
      }
      Item::Mod(item_mod) => {
        let line = item_mod.ident.span().start().line;
        if seen_declaration {
          diags.push(Diagnostic::error(
            rel,
            line,
            "rust-import-band",
            "`mod` declarations must stay in the top module/import band.",
          ));
        }
        let tier = classify_vis(&item_mod.vis);
        let name = item_mod.ident.to_string();
        if let Some((prev_tier, prev_name, prev_line)) = &prev_mod
          && (tier, name.as_str()) < (*prev_tier, prev_name.as_str())
        {
          diags.push(Diagnostic::error(
            rel,
            line,
            "rust-mod-sorted",
            format!(
              "Out-of-order `mod {name}` after `mod {prev_name}` (line {prev_line}); sort non-test `mod` declarations by visibility (`pub` -> `pub(crate)`/`pub(super)` -> private) and alphabetically."
            ),
          ));
        } else {
          prev_mod = Some((tier, name, line));
        }
        if let Some((_, inner_items)) = &item_mod.content {
          check_nested_mod_sorting(rel, inner_items, diags);
        }
      }
      Item::Use(item_use) => {
        let line = item_use.span().start().line;
        if seen_declaration && !has_cfg_test_attrs(&item_use.attrs) {
          diags.push(Diagnostic::error(
            rel,
            line,
            "rust-import-band",
            "`use` statements must stay in the top module/import band.",
          ));
        }
        if let Some(ext_set) = external_crates {
          check_use_tree_roots(rel, line, &item_use.tree, ext_set, diags);
        }
      }
      Item::Macro(item_macro) if item_macro.ident.is_some() && !seen_declaration => {}
      Item::ExternCrate(_) => {}
      _ => {
        seen_declaration = true;
      }
    }
  }
}

fn check_nested_mod_sorting(rel: &str, items: &[Item], diags: &mut Vec<Diagnostic>) {
  let mut prev_mod: Option<(VisTier, String, usize)> = None;
  for item in items {
    if let Item::Mod(item_mod) = item
      && !is_cfg_test_mod(item_mod)
    {
      let line = item_mod.ident.span().start().line;
      let tier = classify_vis(&item_mod.vis);
      let name = item_mod.ident.to_string();
      if let Some((prev_tier, prev_name, prev_line)) = &prev_mod
        && (tier, name.as_str()) < (*prev_tier, prev_name.as_str())
      {
        diags.push(Diagnostic::error(
          rel,
          line,
          "rust-mod-sorted",
          format!(
            "Out-of-order `mod {name}` after `mod {prev_name}` (line {prev_line}); sort non-test `mod` declarations by visibility (`pub` -> `pub(crate)`/`pub(super)` -> private) and alphabetically."
          ),
        ));
      } else {
        prev_mod = Some((tier, name, line));
      }
      if let Some((_, inner_items)) = &item_mod.content {
        check_nested_mod_sorting(rel, inner_items, diags);
      }
    }
  }
}

fn check_use_tree_roots(
  rel: &str,
  line: usize,
  tree: &UseTree,
  external_crates: &BTreeSet<String>,
  diags: &mut Vec<Diagnostic>,
) {
  match tree {
    UseTree::Path(path) => {
      let root = path.ident.to_string();
      if !matches!(root.as_str(), "crate" | "self" | "super") && !external_crates.contains(&root) {
        diags.push(Diagnostic::error(
          rel,
          line,
          "rust-use-prefix",
          format!(
            "Intra-crate `use {root}::...` must start with `crate::`, `self::`, or `super::`."
          ),
        ));
      }
    }
    UseTree::Group(group) => {
      for child in &group.items {
        check_use_tree_roots(rel, line, child, external_crates, diags);
      }
    }
    _ => {}
  }
}

fn check_free_functions(rel: &str, items: &[Item], diags: &mut Vec<Diagnostic>) {
  let mut entries = Vec::new();
  for item in items {
    if let Item::Fn(item_fn) = item
      && !has_cfg_test_attrs(&item_fn.attrs)
    {
      entries.push(FnEntry {
        name: item_fn.sig.ident.to_string(),
        tier: classify_vis(&item_fn.vis),
        sub: ImplSubTier::Regular,
        line: item_fn.sig.ident.span().start().line,
        block: &item_fn.block,
      });
    }
  }
  check_tier_order(rel, "function", &entries, diags);
  check_stepdown_by_tier(rel, &entries, false, diags);
}

fn check_inherent_impl(rel: &str, item_impl: &ItemImpl, diags: &mut Vec<Diagnostic>) {
  let self_ident = extract_self_type_ident(&item_impl.self_ty);
  let mut entries = Vec::new();
  let mut seen_cfg_test_method: Option<(String, usize)> = None;
  for impl_item in &item_impl.items {
    if let ImplItem::Fn(method) = impl_item {
      let name = method.sig.ident.to_string();
      let line = method.sig.ident.span().start().line;
      if has_cfg_test_attrs(&method.attrs) {
        if seen_cfg_test_method.is_none() {
          seen_cfg_test_method = Some((name, line));
        }
        continue;
      }
      if let Some((test_fn, test_line)) = &seen_cfg_test_method {
        diags.push(Diagnostic::error(
          rel,
          line,
          "rust-public-first",
          format!(
            "Production method '{name}' appears after `#[cfg(test)]` method '{test_fn}' (line {test_line})."
          ),
        ));
      }
      entries.push(impl_method_entry(method, self_ident.as_deref()));
    }
  }
  check_tier_order(rel, "method", &entries, diags);
  check_stepdown_by_tier(rel, &entries, true, diags);
}

fn impl_method_entry<'a>(method: &'a ImplItemFn, self_ident: Option<&str>) -> FnEntry<'a> {
  let is_ctor =
    method.sig.receiver().is_none() && return_type_mentions_self(&method.sig.output, self_ident);
  let sub = if is_ctor && method.sig.ident == "new" {
    ImplSubTier::PrimaryNew
  } else if is_ctor {
    ImplSubTier::OtherConstructor
  } else {
    ImplSubTier::Regular
  };
  FnEntry {
    name: method.sig.ident.to_string(),
    tier: classify_vis(&method.vis),
    sub,
    line: method.sig.ident.span().start().line,
    block: &method.block,
  }
}

fn check_tier_order(rel: &str, kind: &str, entries: &[FnEntry<'_>], diags: &mut Vec<Diagnostic>) {
  let bands: Vec<BandEntry<'_, (VisTier, ImplSubTier)>> = entries
    .iter()
    .map(|entry| BandEntry {
      name: entry.name.as_str(),
      tier: (entry.tier, entry.sub),
      line: entry.line,
      span: None,
    })
    .collect();
  check_monotonic_bands(
    &bands,
    |entry, prev| {
      if entry.tier.0 < prev.tier.0 {
        Diagnostic::error(
          rel,
          entry.line,
          "rust-public-first",
          format!(
            "Higher-visibility {kind} '{}' appears after lower-visibility '{}' (line {}).",
            entry.name, prev.name, prev.line
          ),
        )
      } else {
        let msg = if entry.tier.1 == ImplSubTier::PrimaryNew {
          format!(
            "Primary constructor 'new' appears after same-tier item '{}' (line {}); place `fn new` first in its visibility tier.",
            prev.name, prev.line
          )
        } else {
          format!(
            "Associated constructor '{}' appears after same-tier method '{}' (line {}); place `Self`-returning constructors at the top of their visibility tier.",
            entry.name, prev.name, prev.line
          )
        };
        Diagnostic::error(rel, entry.line, "rust-constructor-first", msg)
      }
    },
    diags,
  );
}

fn check_stepdown_by_tier(
  rel: &str,
  entries: &[FnEntry<'_>],
  same_receiver_only: bool,
  diags: &mut Vec<Diagnostic>,
) {
  let nodes: Vec<_> = entries
    .iter()
    .map(|entry| StepdownNode {
      name: entry.name.as_str(),
      tier: (entry.tier, entry.sub),
      line: entry.line,
      span: None,
      body: entry.block,
    })
    .collect();
  check_tiered_call_dag_stepdown(
    rel,
    "rust-call-stepdown",
    &nodes,
    |block, tier_names| collect_rust_callees(block, tier_names, same_receiver_only),
    diags,
  );
}

fn collect_rust_callees(
  block: &syn::Block,
  tier_names: &BTreeSet<&str>,
  same_receiver_only: bool,
) -> BTreeSet<String> {
  let mut visitor = CallCollector { tier_names, same_receiver_only, callees: BTreeSet::new() };
  visitor.visit_block(block);
  visitor.callees
}

struct CallCollector<'a> {
  tier_names: &'a BTreeSet<&'a str>,
  same_receiver_only: bool,
  callees: BTreeSet<String>,
}

impl<'ast> Visit<'ast> for CallCollector<'_> {
  fn visit_item(&mut self, _node: &'ast Item) {}

  fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
    if self.same_receiver_only && is_self_expr(&node.receiver) {
      let method_name = node.method.to_string();
      if self.tier_names.contains(method_name.as_str()) {
        self.callees.insert(method_name);
      }
    }
    syn::visit::visit_expr_method_call(self, node);
  }

  fn visit_expr_call(&mut self, node: &'ast ExprCall) {
    if let Expr::Path(expr_path) = &*node.func {
      self.record_path_ref(expr_path);
    }
    syn::visit::visit_expr_call(self, node);
  }

  fn visit_expr_path(&mut self, node: &'ast ExprPath) {
    self.record_path_ref(node);
    syn::visit::visit_expr_path(self, node);
  }
}

impl CallCollector<'_> {
  fn record_path_ref(&mut self, expr_path: &ExprPath) {
    let segments: Vec<String> =
      expr_path.path.segments.iter().map(|s| s.ident.to_string()).collect();
    let candidate = if self.same_receiver_only {
      (segments.len() == 2 && segments[0] == "Self").then(|| segments[1].as_str())
    } else if segments.len() == 1 {
      Some(segments[0].as_str())
    } else if segments.len() == 2 && segments[0] == "self" {
      Some(segments[1].as_str())
    } else {
      None
    };
    if let Some(name) = candidate
      && self.tier_names.contains(name)
    {
      self.callees.insert(name.to_owned());
    }
  }
}

fn classify_vis(vis: &Visibility) -> VisTier {
  match vis {
    Visibility::Public(_) => VisTier::Public,
    Visibility::Restricted(res) => {
      if res.path.is_ident("self") && res.in_token.is_none() {
        VisTier::Private
      } else {
        VisTier::CrateRestricted
      }
    }
    Visibility::Inherited => VisTier::Private,
  }
}

fn extract_self_type_ident(ty: &Type) -> Option<String> {
  match ty {
    Type::Path(tp) => tp.path.segments.last().map(|s| s.ident.to_string()),
    _ => None,
  }
}

fn return_type_mentions_self(output: &ReturnType, self_ident: Option<&str>) -> bool {
  let ReturnType::Type(_, ty) = output else {
    return false;
  };
  let mut visitor = SelfReturnVisitor { self_ident, found: false };
  visitor.visit_type(ty);
  visitor.found
}

struct SelfReturnVisitor<'a> {
  self_ident: Option<&'a str>,
  found: bool,
}

impl<'ast> Visit<'ast> for SelfReturnVisitor<'_> {
  fn visit_type_path(&mut self, node: &'ast TypePath) {
    if node
      .path
      .segments
      .iter()
      .any(|seg| seg.ident == "Self" || self.self_ident.is_some_and(|name| seg.ident == name))
    {
      self.found = true;
      return;
    }
    syn::visit::visit_type_path(self, node);
  }
}

fn is_self_expr(expr: &Expr) -> bool {
  matches!(expr, Expr::Path(p) if p.path.is_ident("self"))
}

fn is_cfg_test_mod(item_mod: &ItemMod) -> bool {
  has_cfg_test_attrs(&item_mod.attrs)
}

#[cfg(test)]
#[path = "outline_test.rs"]
mod tests;
