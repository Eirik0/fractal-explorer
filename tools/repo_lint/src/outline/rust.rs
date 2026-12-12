//! Rust 3-tier Public-First, same-receiver Call-DAG Stepdown, `use` prefix, and `#[derive]` checks.

use std::collections::{BTreeMap, BTreeSet};

use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{
  Attribute,
  Expr,
  ExprCall,
  ExprMethodCall,
  ExprPath,
  ImplItem,
  ImplItemFn,
  Item,
  ItemFn,
  ItemImpl,
  ItemMod,
  UseTree,
  Visibility,
};

use crate::config::{Diagnostic, has_cfg_test_attrs};
use crate::tarjan::condense_sccs;

const RUST_PRELUDE_AND_PRIMITIVES: &[&str] = &[
  "AsMut",
  "AsRef",
  "Box",
  "Clone",
  "Copy",
  "Default",
  "Drop",
  "Eq",
  "Err",
  "Fn",
  "FnMut",
  "FnOnce",
  "From",
  "Into",
  "IntoIterator",
  "Iterator",
  "None",
  "Ok",
  "Option",
  "Ord",
  "PartialEq",
  "PartialOrd",
  "Result",
  "Self",
  "Send",
  "Sized",
  "Some",
  "String",
  "Sync",
  "TryFrom",
  "TryInto",
  "Vec",
  "bool",
  "char",
  "crate",
  "f32",
  "f64",
  "i8",
  "i16",
  "i32",
  "i64",
  "i128",
  "isize",
  "self",
  "str",
  "super",
  "u8",
  "u16",
  "u32",
  "u64",
  "u128",
  "usize",
];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum VisTier {
  Public = 0,
  CrateRestricted = 1,
  Private = 2,
}

pub(super) fn check_rust_outline(
  rel: &str,
  source: &str,
  external_crates: Option<&BTreeSet<String>>,
  diags: &mut Vec<Diagnostic>,
) {
  let Ok(parsed) = syn::parse_file(source) else {
    return;
  };
  check_derive_sorting_across_file(rel, &parsed, diags);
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
  check_inner_doc_symbols(rel, &parsed, diags);
}

struct FnEntry<'a> {
  name: String,
  tier: VisTier,
  line: usize,
  block: &'a syn::Block,
}

struct DeriveCheckVisitor<'a> {
  rel: &'a str,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for DeriveCheckVisitor<'_> {
  fn visit_attribute(&mut self, attr: &'ast Attribute) {
    if attr.path().is_ident("derive")
      && let Ok(paths) = attr
        .parse_args_with(syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated)
    {
      let names: Vec<String> = paths
        .iter()
        .map(|p| p.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::"))
        .collect();
      if names.windows(2).any(|pair| pair[0] > pair[1]) {
        self.diags.push(Diagnostic::error(
          self.rel,
          attr.span().start().line,
          "rust-derive-sorted",
          format!("Unsorted `#[derive({})]`; sort traits alphabetically.", names.join(", ")),
        ));
      }
    }
    syn::visit::visit_attribute(self, attr);
  }
}

fn check_derive_sorting_across_file(rel: &str, file: &syn::File, diags: &mut Vec<Diagnostic>) {
  let mut visitor = DeriveCheckVisitor { rel, diags };
  visitor.visit_file(file);
}

fn check_import_band_use_prefixes_and_tail_tests(
  rel: &str,
  items: &[Item],
  external_crates: Option<&BTreeSet<String>>,
  diags: &mut Vec<Diagnostic>,
) {
  let mut seen_declaration = false;
  for (idx, item) in items.iter().enumerate() {
    match item {
      Item::Mod(item_mod) if is_cfg_test_mod(item_mod) => {
        if idx != items.len() - 1 {
          diags.push(Diagnostic::error(
            rel,
            item_mod.ident.span().start().line,
            "rust-tail-tests",
            "`#[cfg(test)] mod tests;` must be the final item in the file.",
          ));
        }
      }
      Item::Mod(item_mod) => {
        if seen_declaration {
          diags.push(Diagnostic::error(
            rel,
            item_mod.ident.span().start().line,
            "rust-import-band",
            "`mod` declarations must stay in the top module/import band.",
          ));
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
        line: item_fn.sig.ident.span().start().line,
        block: &item_fn.block,
      });
    }
  }
  check_tier_order(rel, "function", &entries, diags);
  check_stepdown_by_tier(rel, &entries, false, diags);
}

fn check_inherent_impl(rel: &str, item_impl: &ItemImpl, diags: &mut Vec<Diagnostic>) {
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
      entries.push(impl_method_entry(method));
    }
  }
  check_tier_order(rel, "method", &entries, diags);
  check_stepdown_by_tier(rel, &entries, true, diags);
}

fn impl_method_entry(method: &ImplItemFn) -> FnEntry<'_> {
  FnEntry {
    name: method.sig.ident.to_string(),
    tier: classify_vis(&method.vis),
    line: method.sig.ident.span().start().line,
    block: &method.block,
  }
}

fn check_tier_order(rel: &str, kind: &str, entries: &[FnEntry<'_>], diags: &mut Vec<Diagnostic>) {
  let mut max_tier = VisTier::Public;
  let mut max_origin = ("", 0usize);
  for entry in entries {
    if entry.tier < max_tier {
      diags.push(Diagnostic::error(
        rel,
        entry.line,
        "rust-public-first",
        format!(
          "Higher-visibility {kind} '{}' appears after lower-visibility '{}' (line {}).",
          entry.name, max_origin.0, max_origin.1
        ),
      ));
    } else if entry.tier > max_tier || max_origin.1 == 0 {
      max_tier = entry.tier;
      max_origin = (&entry.name, entry.line);
    }
  }
}

fn check_stepdown_by_tier(
  rel: &str,
  entries: &[FnEntry<'_>],
  same_receiver_only: bool,
  diags: &mut Vec<Diagnostic>,
) {
  for tier in [VisTier::Public, VisTier::CrateRestricted, VisTier::Private] {
    let group: Vec<&FnEntry<'_>> = entries.iter().filter(|e| e.tier == tier).collect();
    if group.len() < 2 {
      continue;
    }
    check_single_tier_dag(rel, &group, same_receiver_only, diags);
  }
}

fn check_single_tier_dag(
  rel: &str,
  group: &[&FnEntry<'_>],
  same_receiver_only: bool,
  diags: &mut Vec<Diagnostic>,
) {
  let index_by_name: BTreeMap<&str, usize> =
    group.iter().enumerate().map(|(idx, e)| (e.name.as_str(), idx)).collect();
  let mut edges = vec![BTreeSet::new(); group.len()];
  for (caller_idx, entry) in group.iter().enumerate() {
    let mut visitor =
      CallCollector { index_by_name: &index_by_name, same_receiver_only, callees: BTreeSet::new() };
    visitor.visit_block(entry.block);
    visitor.callees.remove(&caller_idx);
    edges[caller_idx] = visitor.callees;
  }

  let sccs = condense_sccs(group.len(), &edges);
  for (from_idx, targets) in edges.iter().enumerate() {
    for &to_idx in targets {
      if sccs[from_idx] != sccs[to_idx] && from_idx > to_idx {
        let source_fn = group[from_idx];
        let target_fn = group[to_idx];
        diags.push(Diagnostic::error(
          rel,
          source_fn.line,
          "rust-call-stepdown",
          format!(
            "Caller '{}' (line {}) must precede same-tier helper '{}' (line {}).",
            source_fn.name, source_fn.line, target_fn.name, target_fn.line
          ),
        ));
      }
    }
  }
}

struct CallCollector<'a> {
  index_by_name: &'a BTreeMap<&'a str, usize>,
  same_receiver_only: bool,
  callees: BTreeSet<usize>,
}

impl<'ast> Visit<'ast> for CallCollector<'_> {
  fn visit_item(&mut self, _node: &'ast Item) {}

  fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
    if self.same_receiver_only
      && is_self_expr(&node.receiver)
      && let Some(&idx) = self.index_by_name.get(node.method.to_string().as_str())
    {
      self.callees.insert(idx);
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
      && let Some(&idx) = self.index_by_name.get(name)
    {
      self.callees.insert(idx);
    }
  }
}

fn check_inner_doc_symbols(rel: &str, file: &syn::File, diags: &mut Vec<Diagnostic>) {
  let doc_lines: Vec<(usize, String)> = file
    .attrs
    .iter()
    .filter_map(|attr| {
      if attr.path().is_ident("doc")
        && let Ok(nv) = attr.meta.require_name_value()
        && let Expr::Lit(expr_lit) = &nv.value
        && let syn::Lit::Str(s) = &expr_lit.lit
      {
        Some((attr.span().start().line, s.value()))
      } else {
        None
      }
    })
    .collect();
  if doc_lines.is_empty() {
    return;
  }
  let known = collect_declared_and_imported_symbols(&file.items);
  for (line, doc) in doc_lines {
    for sym in extract_intra_doc_brackets(&doc) {
      let root = sym.split("::").next().unwrap_or(&sym);
      if !root.is_empty() && !known.contains(root) {
        diags.push(Diagnostic::error(
          rel,
          line,
          "rust-doc-symbol",
          format!("Module doc reference `[{sym}]` does not match any symbol in `{rel}`."),
        ));
      }
    }
  }
}

fn collect_declared_and_imported_symbols(items: &[Item]) -> BTreeSet<String> {
  let mut names: BTreeSet<String> =
    RUST_PRELUDE_AND_PRIMITIVES.iter().map(|&s| s.to_owned()).collect();
  for item in items {
    match item {
      Item::Const(c) => {
        names.insert(c.ident.to_string());
      }
      Item::Enum(e) => {
        names.insert(e.ident.to_string());
      }
      Item::Fn(ItemFn { sig, .. }) => {
        names.insert(sig.ident.to_string());
      }
      Item::Macro(m) => {
        if let Some(ident) = &m.ident {
          names.insert(ident.to_string());
        }
      }
      Item::Mod(m) => {
        names.insert(m.ident.to_string());
      }
      Item::Static(s) => {
        names.insert(s.ident.to_string());
      }
      Item::Struct(s) => {
        names.insert(s.ident.to_string());
      }
      Item::Trait(t) => {
        names.insert(t.ident.to_string());
      }
      Item::Type(t) => {
        names.insert(t.ident.to_string());
      }
      Item::Use(u) => collect_use_leaf_names(&u.tree, &mut names),
      _ => {}
    }
  }
  names
}

fn collect_use_leaf_names(tree: &UseTree, out: &mut BTreeSet<String>) {
  match tree {
    UseTree::Path(p) => collect_use_leaf_names(&p.tree, out),
    UseTree::Name(n) => {
      out.insert(n.ident.to_string());
    }
    UseTree::Rename(r) => {
      out.insert(r.rename.to_string());
    }
    UseTree::Group(g) => {
      for child in &g.items {
        collect_use_leaf_names(child, out);
      }
    }
    UseTree::Glob(_) => {}
  }
}

fn extract_intra_doc_brackets(line: &str) -> Vec<String> {
  let bytes = line.as_bytes();
  let mut out = Vec::new();
  let mut idx = 0;
  let mut in_backticks = false;
  while idx < bytes.len() {
    if bytes[idx] == b'`' {
      in_backticks = !in_backticks;
      idx += 1;
      continue;
    }
    if !in_backticks
      && bytes[idx] == b'['
      && (idx == 0 || bytes[idx - 1] != b'#')
      && let Some(rel_end) = line[idx + 1..].find(']')
    {
      let close = idx + 1 + rel_end;
      let next = bytes.get(close + 1).copied();
      let raw_inner = line[idx + 1..close].trim().trim_matches('`');
      if !matches!(next, Some(b'(' | b':' | b'[')) && is_plausible_rust_symbol(raw_inner) {
        out.push(raw_inner.trim_end_matches("()").to_owned());
      }
      idx = close + 1;
      continue;
    }
    idx += 1;
  }
  out
}

fn is_plausible_rust_symbol(raw: &str) -> bool {
  let cleaned = raw.trim_end_matches("()");
  !cleaned.is_empty()
    && !matches!(cleaned, "x" | "X")
    && !cleaned.starts_with('!')
    && cleaned.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
    && cleaned.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == ':')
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

fn is_self_expr(expr: &Expr) -> bool {
  matches!(expr, Expr::Path(p) if p.path.is_ident("self"))
}

fn is_cfg_test_mod(item_mod: &ItemMod) -> bool {
  has_cfg_test_attrs(&item_mod.attrs)
}

#[cfg(test)]
#[path = "rust_test.rs"]
mod tests;
