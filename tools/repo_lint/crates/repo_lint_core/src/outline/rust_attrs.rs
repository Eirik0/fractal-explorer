//! Rust `#[derive]` sorting, `Drop` `#[must_use]`, and `#[target_feature]` `#[inline]` gates.

use std::collections::BTreeMap;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{
  Arm,
  AttrStyle,
  Attribute,
  Block,
  Field,
  ForeignItem,
  ImplItem,
  ImplItemFn,
  ImplItemMacro,
  Item,
  ItemFn,
  ItemImpl,
  ItemMacro,
  ItemMod,
  Local,
  Meta,
  Path,
  Stmt,
  StmtMacro,
  Token,
  TraitItem,
  Type,
  Variant,
  Visibility,
};

use crate::diagnostics::Diagnostic;
use crate::hygiene::{has_cfg_test_attrs, item_is_cfg_test};

#[derive(Clone, Copy, Eq, PartialEq)]
enum InlineAttr {
  None,
  Hint,
  Never,
  Always,
}

struct TargetFeatureFn<'a> {
  name: &'a str,
  line: usize,
  is_private: bool,
  inline_attr: InlineAttr,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum AttrRank {
  Doc = 0,
  Cfg = 1,
  LinkageOrPath = 2,
  Repr = 3,
  Derive = 4,
  DeriveHelper = 5,
  MustUse = 6,
  Inline = 7,
  TargetFeature = 8,
  Test = 9,
  TestModifier = 10,
  LintControl = 11,
}

pub(super) fn check_rust_item_attributes(rel: &str, file: &syn::File, diags: &mut Vec<Diagnostic>) {
  check_rust_attr_order_and_derives(rel, file, diags);
  check_drop_types_carry_must_use(rel, file, diags);
  check_target_feature_inline_across_file(rel, file, diags);
}

pub(super) fn check_rust_attr_order_and_derives(
  rel: &str,
  file: &syn::File,
  diags: &mut Vec<Diagnostic>,
) {
  check_attr_order_across_file(rel, file, diags);
  check_derive_sorting_across_file(rel, file, diags);
}

fn check_attr_order_across_file(rel: &str, file: &syn::File, diags: &mut Vec<Diagnostic>) {
  let mut visitor = AttrOrderVisitor { rel, diags };
  visitor.visit_file(file);
}

struct AttrOrderVisitor<'a> {
  rel: &'a str,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for AttrOrderVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    if let Some(attrs) = outer_item_attrs(item) {
      validate_outer_attr_slice(self.rel, attrs, self.diags);
    }
    syn::visit::visit_item(self, item);
  }

  fn visit_impl_item(&mut self, node: &'ast ImplItem) {
    if let Some(attrs) = outer_impl_item_attrs(node) {
      validate_outer_attr_slice(self.rel, attrs, self.diags);
    }
    syn::visit::visit_impl_item(self, node);
  }

  fn visit_trait_item(&mut self, node: &'ast TraitItem) {
    if let Some(attrs) = outer_trait_item_attrs(node) {
      validate_outer_attr_slice(self.rel, attrs, self.diags);
    }
    syn::visit::visit_trait_item(self, node);
  }

  fn visit_foreign_item(&mut self, node: &'ast ForeignItem) {
    if let Some(attrs) = outer_foreign_item_attrs(node) {
      validate_outer_attr_slice(self.rel, attrs, self.diags);
    }
    syn::visit::visit_foreign_item(self, node);
  }

  fn visit_variant(&mut self, node: &'ast Variant) {
    validate_outer_attr_slice(self.rel, &node.attrs, self.diags);
    syn::visit::visit_variant(self, node);
  }

  fn visit_field(&mut self, node: &'ast Field) {
    validate_outer_attr_slice(self.rel, &node.attrs, self.diags);
    syn::visit::visit_field(self, node);
  }

  fn visit_arm(&mut self, node: &'ast Arm) {
    validate_outer_attr_slice(self.rel, &node.attrs, self.diags);
    syn::visit::visit_arm(self, node);
  }

  fn visit_local(&mut self, node: &'ast Local) {
    validate_outer_attr_slice(self.rel, &node.attrs, self.diags);
    syn::visit::visit_local(self, node);
  }
}

fn validate_outer_attr_slice(rel: &str, attrs: &[Attribute], diags: &mut Vec<Diagnostic>) {
  let mut prev: Option<(AttrRank, String, usize)> = None;
  for attr in attrs {
    if matches!(attr.style, AttrStyle::Inner(_)) {
      continue;
    }
    let line = attr.span().start().line;
    let mut ranked = Vec::new();
    for_each_effective_meta(&attr.meta, &mut |meta| {
      ranked.push(classify_meta_rank(meta));
    });
    for (rank, label) in ranked {
      if let Some((prev_rank, prev_label, prev_line)) = &prev
        && rank < *prev_rank
      {
        diags.push(Diagnostic::error(
          rel,
          line,
          "rust-attr-order",
          format!(
            "Out-of-order attribute `{}` after `{}` (line {prev_line}); order outer attributes as `/// doc` -> `#[cfg]` -> `#[repr]` -> `#[derive]` (+ helpers) -> `#[must_use]` -> `#[inline]` -> `#[target_feature]` -> `#[expect]`.",
            format_attr_label(&label),
            format_attr_label(prev_label),
          ),
        ));
      } else {
        prev = Some((rank, label, line));
      }
    }
  }
}

fn classify_meta_rank(meta: &Meta) -> (AttrRank, String) {
  let path = meta.path();
  if let Some(ident) = path.get_ident() {
    let name = ident.to_string();
    let rank = match name.as_str() {
      "doc" => AttrRank::Doc,
      "cfg" => AttrRank::Cfg,
      "export_name" | "link_section" | "macro_export" | "macro_use" | "no_mangle" | "path"
      | "used" => AttrRank::LinkageOrPath,
      "repr" => AttrRank::Repr,
      "derive" => AttrRank::Derive,
      "must_use" => AttrRank::MustUse,
      "cold" | "inline" | "track_caller" => AttrRank::Inline,
      "target_feature" => AttrRank::TargetFeature,
      "bench" | "test" => AttrRank::Test,
      "ignore" | "should_panic" => AttrRank::TestModifier,
      "allow" | "deny" | "expect" | "forbid" | "warn" => AttrRank::LintControl,
      _ => AttrRank::DeriveHelper,
    };
    return (rank, name);
  }
  let full = path.segments.iter().map(|seg| seg.ident.to_string()).collect::<Vec<_>>().join("::");
  let rank = if path.segments.last().is_some_and(|seg| seg.ident == "test") {
    AttrRank::Test
  } else {
    AttrRank::DeriveHelper
  };
  (rank, full)
}

fn format_attr_label(name: &str) -> String {
  if name == "doc" { "/// doc".to_owned() } else { format!("#[{name}]") }
}

fn outer_item_attrs(item: &Item) -> Option<&[Attribute]> {
  match item {
    Item::Const(i) => Some(&i.attrs),
    Item::Enum(i) => Some(&i.attrs),
    Item::ExternCrate(i) => Some(&i.attrs),
    Item::Fn(i) => Some(&i.attrs),
    Item::ForeignMod(i) => Some(&i.attrs),
    Item::Impl(i) => Some(&i.attrs),
    Item::Macro(i) => Some(&i.attrs),
    Item::Mod(i) => Some(&i.attrs),
    Item::Static(i) => Some(&i.attrs),
    Item::Struct(i) => Some(&i.attrs),
    Item::Trait(i) => Some(&i.attrs),
    Item::TraitAlias(i) => Some(&i.attrs),
    Item::Type(i) => Some(&i.attrs),
    Item::Union(i) => Some(&i.attrs),
    Item::Use(i) => Some(&i.attrs),
    _ => None,
  }
}

fn outer_impl_item_attrs(node: &ImplItem) -> Option<&[Attribute]> {
  match node {
    ImplItem::Const(i) => Some(&i.attrs),
    ImplItem::Fn(i) => Some(&i.attrs),
    ImplItem::Macro(i) => Some(&i.attrs),
    ImplItem::Type(i) => Some(&i.attrs),
    _ => None,
  }
}

fn outer_trait_item_attrs(node: &TraitItem) -> Option<&[Attribute]> {
  match node {
    TraitItem::Const(i) => Some(&i.attrs),
    TraitItem::Fn(i) => Some(&i.attrs),
    TraitItem::Macro(i) => Some(&i.attrs),
    TraitItem::Type(i) => Some(&i.attrs),
    _ => None,
  }
}

fn outer_foreign_item_attrs(node: &ForeignItem) -> Option<&[Attribute]> {
  match node {
    ForeignItem::Fn(i) => Some(&i.attrs),
    ForeignItem::Macro(i) => Some(&i.attrs),
    ForeignItem::Static(i) => Some(&i.attrs),
    ForeignItem::Type(i) => Some(&i.attrs),
    _ => None,
  }
}

fn check_derive_sorting_across_file(rel: &str, file: &syn::File, diags: &mut Vec<Diagnostic>) {
  let mut visitor = DeriveCheckVisitor { rel, diags };
  visitor.visit_file(file);
}

struct DeriveCheckVisitor<'a> {
  rel: &'a str,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for DeriveCheckVisitor<'_> {
  fn visit_attribute(&mut self, attr: &'ast Attribute) {
    if attr.path().is_ident("derive")
      && let Ok(paths) = attr.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)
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

fn check_drop_types_carry_must_use(rel: &str, file: &syn::File, diags: &mut Vec<Diagnostic>) {
  let mut visitor = DropMustUseVisitor { rel, scopes: Vec::new(), diags };
  visitor.visit_items_in_new_scope(&file.items);
}

#[derive(Clone, Copy)]
struct DeclaredType {
  line: usize,
  has_must_use: bool,
}

type TypeScope = BTreeMap<String, DeclaredType>;

struct DropMustUseVisitor<'a> {
  rel: &'a str,
  scopes: Vec<TypeScope>,
  diags: &'a mut Vec<Diagnostic>,
}

impl DropMustUseVisitor<'_> {
  fn visit_items_in_new_scope(&mut self, items: &[Item]) {
    let mut scope = TypeScope::new();
    for item in items {
      record_declared_type_in_scope(item, &mut scope);
    }
    self.scopes.push(scope);
    for item in items {
      if !item_is_cfg_test(item) {
        self.visit_item(item);
      }
    }
    self.scopes.pop();
  }

  fn lookup_declared_type(&self, name: &str) -> Option<DeclaredType> {
    self.scopes.iter().rev().find_map(|scope| scope.get(name).copied())
  }
}

impl<'ast> Visit<'ast> for DropMustUseVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    if !item_is_cfg_test(item) {
      syn::visit::visit_item(self, item);
    }
  }

  fn visit_item_mod(&mut self, node: &'ast ItemMod) {
    if !has_cfg_test_attrs(&node.attrs)
      && let Some((_, items)) = &node.content
    {
      self.visit_items_in_new_scope(items);
    }
  }

  fn visit_block(&mut self, node: &'ast Block) {
    let mut scope = TypeScope::new();
    for stmt in &node.stmts {
      if let Stmt::Item(item) = stmt {
        record_declared_type_in_scope(item, &mut scope);
      }
    }
    self.scopes.push(scope);
    for stmt in &node.stmts {
      self.visit_stmt(stmt);
    }
    self.scopes.pop();
  }

  fn visit_item_impl(&mut self, item_impl: &'ast ItemImpl) {
    if !has_cfg_test_attrs(&item_impl.attrs)
      && let Some((trait_path, _)) = &item_impl.trait_
      && trait_path.segments.last().is_some_and(|seg| seg.ident == "Drop")
    {
      let drop_line = item_impl.span().start().line;
      match extract_type_ident(&item_impl.self_ty) {
        Some(type_name) => match self.lookup_declared_type(&type_name) {
          Some(DeclaredType { has_must_use: true, .. }) => {}
          Some(DeclaredType { line: type_line, has_must_use: false }) => {
            self.diags.push(Diagnostic::error(
              self.rel,
              type_line,
              "rust-drop-must-use",
              format!(
                "Type '{type_name}' implements `Drop` (line {drop_line}) without type-level `#[must_use]`."
              ),
            ));
          }
          None => {
            self.diags.push(Diagnostic::error(
              self.rel,
              drop_line,
              "rust-drop-must-use",
              format!(
                "`impl Drop` for '{type_name}' must live in the same module as its `#[must_use]` type definition."
              ),
            ));
          }
        },
        None => {
          self.diags.push(Diagnostic::error(
            self.rel,
            drop_line,
            "rust-drop-must-use",
            "`impl Drop` target must resolve to a local `#[must_use]` struct or enum.".to_owned(),
          ));
        }
      }
    }
    syn::visit::visit_item_impl(self, item_impl);
  }
}

fn record_declared_type_in_scope(item: &Item, scope: &mut TypeScope) {
  match item {
    Item::Struct(s) if !has_cfg_test_attrs(&s.attrs) => {
      scope.insert(
        s.ident.to_string(),
        DeclaredType {
          line: s.ident.span().start().line,
          has_must_use: attrs_have_must_use(&s.attrs),
        },
      );
    }
    Item::Enum(e) if !has_cfg_test_attrs(&e.attrs) => {
      scope.insert(
        e.ident.to_string(),
        DeclaredType {
          line: e.ident.span().start().line,
          has_must_use: attrs_have_must_use(&e.attrs),
        },
      );
    }
    _ => {}
  }
}

fn check_target_feature_inline_across_file(
  rel: &str,
  file: &syn::File,
  diags: &mut Vec<Diagnostic>,
) {
  let mut visitor = TargetFeatureVisitor { rel, in_cfg_test: false, diags };
  visitor.visit_file(file);
}

struct TargetFeatureVisitor<'a> {
  rel: &'a str,
  in_cfg_test: bool,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for TargetFeatureVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    let prev = self.in_cfg_test;
    self.in_cfg_test = self.in_cfg_test || item_is_cfg_test(item);
    if !self.in_cfg_test {
      syn::visit::visit_item(self, item);
    }
    self.in_cfg_test = prev;
  }

  fn visit_item_fn(&mut self, node: &'ast ItemFn) {
    if !has_cfg_test_attrs(&node.attrs) {
      let (has_tf, inline_attr) = inspect_fn_attrs(&node.attrs);
      if has_tf {
        let name = node.sig.ident.to_string();
        validate_target_feature_inline(
          self.rel,
          &TargetFeatureFn {
            name: &name,
            line: node.sig.ident.span().start().line,
            is_private: is_private_vis(&node.vis),
            inline_attr,
          },
          self.diags,
        );
      }
    }
    syn::visit::visit_item_fn(self, node);
  }

  fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
    if !has_cfg_test_attrs(&node.attrs) {
      let (has_tf, inline_attr) = inspect_fn_attrs(&node.attrs);
      if has_tf {
        let name = node.sig.ident.to_string();
        validate_target_feature_inline(
          self.rel,
          &TargetFeatureFn {
            name: &name,
            line: node.sig.ident.span().start().line,
            is_private: is_private_vis(&node.vis),
            inline_attr,
          },
          self.diags,
        );
      }
    }
    syn::visit::visit_impl_item_fn(self, node);
  }

  fn visit_item_macro(&mut self, node: &'ast ItemMacro) {
    if !has_cfg_test_attrs(&node.attrs)
      && (inspect_fn_attrs(&node.attrs).0 || tokens_contain_target_feature(&node.mac.tokens))
    {
      push_macro_target_feature_diag(self.rel, node.span().start().line, self.diags);
    }
    syn::visit::visit_item_macro(self, node);
  }

  fn visit_impl_item_macro(&mut self, node: &'ast ImplItemMacro) {
    if !has_cfg_test_attrs(&node.attrs)
      && (inspect_fn_attrs(&node.attrs).0 || tokens_contain_target_feature(&node.mac.tokens))
    {
      push_macro_target_feature_diag(self.rel, node.span().start().line, self.diags);
    }
    syn::visit::visit_impl_item_macro(self, node);
  }

  fn visit_stmt_macro(&mut self, node: &'ast StmtMacro) {
    if !has_cfg_test_attrs(&node.attrs)
      && (inspect_fn_attrs(&node.attrs).0 || tokens_contain_target_feature(&node.mac.tokens))
    {
      push_macro_target_feature_diag(self.rel, node.span().start().line, self.diags);
    }
    syn::visit::visit_stmt_macro(self, node);
  }
}

fn tokens_contain_target_feature(tokens: &TokenStream) -> bool {
  for tree in tokens.clone() {
    if let TokenTree::Group(group) = tree {
      if group.delimiter() == Delimiter::Bracket
        && let Ok(meta) = syn::parse2::<Meta>(group.stream())
        && inspect_single_meta(&meta).0
      {
        return true;
      }
      if tokens_contain_target_feature(&group.stream()) {
        return true;
      }
    }
  }
  false
}

fn push_macro_target_feature_diag(rel: &str, line: usize, diags: &mut Vec<Diagnostic>) {
  diags.push(Diagnostic::error(
    rel,
    line,
    "rust-target-feature-inline",
    "`#[target_feature]` functions must be direct `fn` items so inline boundaries are AST-verified."
      .to_owned(),
  ));
}

fn validate_target_feature_inline(
  rel: &str,
  spec: &TargetFeatureFn<'_>,
  diags: &mut Vec<Diagnostic>,
) {
  match spec.inline_attr {
    InlineAttr::Always => {
      diags.push(Diagnostic::error(
        rel,
        spec.line,
        "rust-target-feature-inline",
        format!("`#[target_feature]` function '{}' must not use `#[inline(always)]`.", spec.name),
      ));
    }
    InlineAttr::Hint if !spec.is_private => {
      diags.push(Diagnostic::error(
        rel,
        spec.line,
        "rust-target-feature-inline",
        format!(
          "Cross-boundary `#[target_feature]` entrypoint '{}' must not carry `#[inline]`.",
          spec.name
        ),
      ));
    }
    InlineAttr::None | InlineAttr::Never if spec.is_private => {
      diags.push(Diagnostic::error(
        rel,
        spec.line,
        "rust-target-feature-inline",
        format!("Private `#[target_feature]` helper '{}' must carry `#[inline]`.", spec.name),
      ));
    }
    _ => {}
  }
}

fn attrs_have_must_use(attrs: &[Attribute]) -> bool {
  let mut found = false;
  for attr in attrs {
    for_each_effective_meta(&attr.meta, &mut |meta| {
      if meta.path().is_ident("must_use") {
        found = true;
      }
    });
  }
  found
}

fn inspect_fn_attrs(attrs: &[Attribute]) -> (bool, InlineAttr) {
  let mut has_tf = false;
  let mut inline_attr = InlineAttr::None;
  for attr in attrs {
    let (tf, inl) = inspect_single_meta(&attr.meta);
    has_tf |= tf;
    inline_attr = merge_inline(inline_attr, inl);
  }
  (has_tf, inline_attr)
}

fn inspect_single_meta(root: &Meta) -> (bool, InlineAttr) {
  let mut has_tf = false;
  let mut inline_attr = InlineAttr::None;
  for_each_effective_meta(root, &mut |meta| {
    if meta.path().is_ident("target_feature") {
      has_tf = true;
    } else if meta.path().is_ident("inline") {
      let kind = match meta {
        Meta::List(list) => match list.tokens.to_string().trim() {
          "always" => InlineAttr::Always,
          "never" => InlineAttr::Never,
          _ => InlineAttr::None,
        },
        Meta::Path(_) | Meta::NameValue(_) => InlineAttr::Hint,
      };
      inline_attr = merge_inline(inline_attr, kind);
    }
  });
  (has_tf, inline_attr)
}

fn for_each_effective_meta(meta: &Meta, f: &mut impl FnMut(&Meta)) {
  if meta.path().is_ident("cfg_attr") {
    if let Meta::List(list) = meta
      && let Ok(nested) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
    {
      for inner in nested.iter().skip(1) {
        for_each_effective_meta(inner, f);
      }
    }
  } else {
    f(meta);
  }
}

const fn merge_inline(lhs: InlineAttr, rhs: InlineAttr) -> InlineAttr {
  match (lhs, rhs) {
    (InlineAttr::Always, _) | (_, InlineAttr::Always) => InlineAttr::Always,
    (InlineAttr::Never, _) | (_, InlineAttr::Never) => InlineAttr::Never,
    (InlineAttr::Hint, _) | (_, InlineAttr::Hint) => InlineAttr::Hint,
    (InlineAttr::None, InlineAttr::None) => InlineAttr::None,
  }
}

fn is_private_vis(vis: &Visibility) -> bool {
  match vis {
    Visibility::Inherited => true,
    Visibility::Restricted(res) => res.path.is_ident("self") && res.in_token.is_none(),
    Visibility::Public(_) => false,
  }
}

fn extract_type_ident(ty: &Type) -> Option<String> {
  match ty {
    Type::Path(tp) => tp.path.segments.last().map(|s| s.ident.to_string()),
    _ => None,
  }
}

#[cfg(test)]
#[path = "rust_attrs_test.rs"]
mod tests;
