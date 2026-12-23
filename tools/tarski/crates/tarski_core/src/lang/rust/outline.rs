//! Rust 3-tier Public-First and same-receiver Call-DAG Stepdown checks across functions and
//! inherent `impl` blocks.

use std::collections::BTreeSet;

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
  ReturnType,
  Type,
  TypePath,
};

use super::attributes::check_rust_item_attributes;
use super::docs::check_inner_doc_symbols;
use super::imports::{
  VisibilityTier,
  check_import_band_use_prefixes_and_tail_tests,
  classify_visibility,
};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::has_cfg_test_attributes;
use crate::rules::ordering::{BandEntry, check_monotonic_bands};
use crate::rules::stepdown::{StepdownNode, check_tiered_call_dag_stepdown};
use crate::rules::text_fix::SourceLineContext;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum ImplSubTier {
  PrimaryNew = 0,
  OtherConstructor = 1,
  Regular = 2,
}

pub(super) fn check_rust_outline(
  context: &SourceLineContext<'_>,
  parsed: &syn::File,
  external_crates: Option<&BTreeSet<String>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  check_rust_item_attributes(context, parsed, diagnostics);
  check_import_band_use_prefixes_and_tail_tests(
    context,
    &parsed.attrs,
    &parsed.items,
    external_crates,
    diagnostics,
  );
  check_free_functions(context.path, &parsed.items, diagnostics);
  for item in &parsed.items {
    if let Item::Impl(item_impl) = item
      && item_impl.trait_.is_none()
      && !has_cfg_test_attributes(&item_impl.attrs)
    {
      check_inherent_impl(context.path, item_impl, diagnostics);
    }
  }
  check_inner_doc_symbols(context.path, parsed, diagnostics);
}

struct FnEntry<'a> {
  name: String,
  tier: VisibilityTier,
  sub: ImplSubTier,
  line: usize,
  block: &'a syn::Block,
}

fn check_free_functions(path: &RepoPath, items: &[Item], diagnostics: &mut Vec<Diagnostic>) {
  let mut entries = Vec::new();
  for item in items {
    if let Item::Fn(item_fn) = item
      && !has_cfg_test_attributes(&item_fn.attrs)
    {
      entries.push(FnEntry {
        name: item_fn.sig.ident.to_string(),
        tier: classify_visibility(&item_fn.vis),
        sub: ImplSubTier::Regular,
        line: item_fn.sig.ident.span().start().line,
        block: &item_fn.block,
      });
    }
  }
  check_tier_order(path, "function", &entries, diagnostics);
  check_stepdown_by_tier(path, &entries, false, diagnostics);
}

fn check_inherent_impl(path: &RepoPath, item_impl: &ItemImpl, diagnostics: &mut Vec<Diagnostic>) {
  let self_identifier = extract_self_type_identifier(&item_impl.self_ty);
  let mut entries = Vec::new();
  let mut seen_cfg_test_method: Option<(String, usize)> = None;
  for impl_item in &item_impl.items {
    if let ImplItem::Fn(method) = impl_item {
      let name = method.sig.ident.to_string();
      let line = method.sig.ident.span().start().line;
      if has_cfg_test_attributes(&method.attrs) {
        if seen_cfg_test_method.is_none() {
          seen_cfg_test_method = Some((name, line));
        }
        continue;
      }
      if let Some((test_fn, test_line)) = &seen_cfg_test_method {
        diagnostics.push(Diagnostic::error(
          path,
          line,
          "rust-public-first",
          format!(
            "Production method '{name}' appears after `#[cfg(test)]` method '{test_fn}' (line {test_line})."
          ),
        ));
      }
      entries.push(impl_method_entry(method, self_identifier.as_deref()));
    }
  }
  check_tier_order(path, "method", &entries, diagnostics);
  check_stepdown_by_tier(path, &entries, true, diagnostics);
}

fn impl_method_entry<'a>(method: &'a ImplItemFn, self_identifier: Option<&str>) -> FnEntry<'a> {
  let is_constructor = method.sig.receiver().is_none()
    && return_type_mentions_self(&method.sig.output, self_identifier);
  let sub = if is_constructor && method.sig.ident == "new" {
    ImplSubTier::PrimaryNew
  } else if is_constructor {
    ImplSubTier::OtherConstructor
  } else {
    ImplSubTier::Regular
  };
  FnEntry {
    name: method.sig.ident.to_string(),
    tier: classify_visibility(&method.vis),
    sub,
    line: method.sig.ident.span().start().line,
    block: &method.block,
  }
}

fn check_tier_order(
  path: &RepoPath,
  kind: &str,
  entries: &[FnEntry<'_>],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let bands: Vec<BandEntry<'_, (VisibilityTier, ImplSubTier)>> = entries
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
    |entry, previous| {
      if entry.tier.0 < previous.tier.0 {
        Diagnostic::error(
          path,
          entry.line,
          "rust-public-first",
          format!(
            "Higher-visibility {kind} '{}' appears after lower-visibility '{}' (line {}).",
            entry.name, previous.name, previous.line
          ),
        )
      } else {
        let message = if entry.tier.1 == ImplSubTier::PrimaryNew {
          format!(
            "Primary constructor 'new' appears after same-tier item '{}' (line {}); place `fn new` first in its visibility tier.",
            previous.name, previous.line
          )
        } else {
          format!(
            "Associated constructor '{}' appears after same-tier method '{}' (line {}); place `Self`-returning constructors at the top of their visibility tier.",
            entry.name, previous.name, previous.line
          )
        };
        Diagnostic::error(path, entry.line, "rust-constructor-first", message)
      }
    },
    diagnostics,
  );
}

fn check_stepdown_by_tier(
  path: &RepoPath,
  entries: &[FnEntry<'_>],
  same_receiver_only: bool,
  diagnostics: &mut Vec<Diagnostic>,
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
    path,
    "rust-call-stepdown",
    &nodes,
    |block, tier_names| collect_rust_callees(block, tier_names, same_receiver_only),
    diagnostics,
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
    if self.same_receiver_only && is_self_expression(&node.receiver) {
      let method_name = node.method.to_string();
      if self.tier_names.contains(method_name.as_str()) {
        self.callees.insert(method_name);
      }
    }
    syn::visit::visit_expr_method_call(self, node);
  }

  fn visit_expr_call(&mut self, node: &'ast ExprCall) {
    if let Expr::Path(expression_path) = &*node.func {
      self.record_path_ref(expression_path);
    }
    syn::visit::visit_expr_call(self, node);
  }

  fn visit_expr_path(&mut self, node: &'ast ExprPath) {
    self.record_path_ref(node);
    syn::visit::visit_expr_path(self, node);
  }
}

impl CallCollector<'_> {
  fn record_path_ref(&mut self, expression_path: &ExprPath) {
    let segments: Vec<String> =
      expression_path.path.segments.iter().map(|s| s.ident.to_string()).collect();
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

fn extract_self_type_identifier(rust_type: &Type) -> Option<String> {
  match rust_type {
    Type::Path(type_path) => type_path.path.segments.last().map(|s| s.ident.to_string()),
    _ => None,
  }
}

fn return_type_mentions_self(output: &ReturnType, self_identifier: Option<&str>) -> bool {
  let ReturnType::Type(_, return_type) = output else {
    return false;
  };
  let mut visitor = SelfReturnVisitor { self_identifier, found: false };
  visitor.visit_type(return_type);
  visitor.found
}

struct SelfReturnVisitor<'a> {
  self_identifier: Option<&'a str>,
  found: bool,
}

impl<'ast> Visit<'ast> for SelfReturnVisitor<'_> {
  fn visit_type_path(&mut self, node: &'ast TypePath) {
    if node.path.segments.iter().any(|segment| {
      segment.ident == "Self" || self.self_identifier.is_some_and(|name| segment.ident == name)
    }) {
      self.found = true;
      return;
    }
    syn::visit::visit_type_path(self, node);
  }
}

fn is_self_expression(expression: &Expr) -> bool {
  matches!(expression, Expr::Path(p) if p.path.is_ident("self"))
}

#[cfg(test)]
#[path = "outline_test.rs"]
mod tests;
