//! Rust `Drop` `#[must_use]` (`rust-drop-must-use`) and `#[target_feature]` `#[inline]`
//! (`rust-target-feature-inline`) AST verifiers.

use std::collections::BTreeMap;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{
  Attribute,
  Block,
  ImplItemFn,
  ImplItemMacro,
  Item,
  ItemFn,
  ItemImpl,
  ItemMacro,
  ItemMod,
  Meta,
  Stmt,
  StmtMacro,
  Type,
  Visibility,
};

use super::attribute_order::{check_rust_attribute_order, for_each_effective_meta};
use super::derives::check_rust_derives;
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::text_fix::SourceLineContext;
use crate::rules::{has_cfg_test_attributes, item_is_cfg_test};

#[derive(Clone, Copy, Eq, PartialEq)]
enum InlineAttribute {
  None,
  Hint,
  Never,
  Always,
}

struct TargetFeatureFn<'a> {
  name: &'a str,
  line: usize,
  is_private: bool,
  inline_attribute: InlineAttribute,
}

pub(super) fn check_rust_item_attributes(
  context: &SourceLineContext<'_>,
  file: &syn::File,
  diagnostics: &mut Vec<Diagnostic>,
) {
  check_rust_attribute_order(context, file, diagnostics);
  check_rust_derives(context, file, diagnostics);
  check_drop_types_carry_must_use(context.path, file, diagnostics);
  check_target_feature_inline_across_file(context.path, file, diagnostics);
}

fn check_drop_types_carry_must_use(
  path: &RepoPath,
  file: &syn::File,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut visitor = DropMustUseVisitor { path, scopes: Vec::new(), diagnostics };
  visitor.visit_items_in_new_scope(&file.items);
}

#[derive(Clone, Copy)]
struct DeclaredType {
  line: usize,
  has_must_use: bool,
}

type TypeScope = BTreeMap<String, DeclaredType>;

struct DropMustUseVisitor<'a> {
  path: &'a RepoPath,
  scopes: Vec<TypeScope>,
  diagnostics: &'a mut Vec<Diagnostic>,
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
    if !has_cfg_test_attributes(&node.attrs)
      && let Some((_, items)) = &node.content
    {
      self.visit_items_in_new_scope(items);
    }
  }

  fn visit_block(&mut self, node: &'ast Block) {
    let mut scope = TypeScope::new();
    for statement in &node.stmts {
      if let Stmt::Item(item) = statement {
        record_declared_type_in_scope(item, &mut scope);
      }
    }
    self.scopes.push(scope);
    for statement in &node.stmts {
      self.visit_stmt(statement);
    }
    self.scopes.pop();
  }

  fn visit_item_impl(&mut self, item_impl: &'ast ItemImpl) {
    if !has_cfg_test_attributes(&item_impl.attrs)
      && let Some((trait_path, _)) = &item_impl.trait_
      && trait_path.segments.last().is_some_and(|segment| segment.ident == "Drop")
    {
      let drop_line = item_impl.span().start().line;
      match extract_type_identifier(&item_impl.self_ty) {
        Some(type_name) => match self.lookup_declared_type(&type_name) {
          Some(DeclaredType { has_must_use: true, .. }) => {}
          Some(DeclaredType { line: type_line, has_must_use: false }) => {
            self.diagnostics.push(Diagnostic::error(
              self.path,
              type_line,
              "rust-drop-must-use",
              format!(
                "Type '{type_name}' implements `Drop` (line {drop_line}) without type-level `#[must_use]`."
              ),
            ));
          }
          None => {
            self.diagnostics.push(Diagnostic::error(
              self.path,
              drop_line,
              "rust-drop-must-use",
              format!(
                "`impl Drop` for '{type_name}' must live in the same module as its `#[must_use]` type definition."
              ),
            ));
          }
        },
        None => {
          self.diagnostics.push(Diagnostic::error(
            self.path,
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
    Item::Struct(s) if !has_cfg_test_attributes(&s.attrs) => {
      scope.insert(
        s.ident.to_string(),
        DeclaredType {
          line: s.ident.span().start().line,
          has_must_use: attributes_have_must_use(&s.attrs),
        },
      );
    }
    Item::Enum(e) if !has_cfg_test_attributes(&e.attrs) => {
      scope.insert(
        e.ident.to_string(),
        DeclaredType {
          line: e.ident.span().start().line,
          has_must_use: attributes_have_must_use(&e.attrs),
        },
      );
    }
    _ => {}
  }
}

fn check_target_feature_inline_across_file(
  path: &RepoPath,
  file: &syn::File,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut visitor = TargetFeatureVisitor { path, in_cfg_test: false, diagnostics };
  visitor.visit_file(file);
}

struct TargetFeatureVisitor<'a> {
  path: &'a RepoPath,
  in_cfg_test: bool,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for TargetFeatureVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    let previous = self.in_cfg_test;
    self.in_cfg_test = self.in_cfg_test || item_is_cfg_test(item);
    if !self.in_cfg_test {
      syn::visit::visit_item(self, item);
    }
    self.in_cfg_test = previous;
  }

  fn visit_item_fn(&mut self, node: &'ast ItemFn) {
    if !has_cfg_test_attributes(&node.attrs) {
      let (has_target_feature, inline_attribute) = inspect_fn_attributes(&node.attrs);
      if has_target_feature {
        let name = node.sig.ident.to_string();
        validate_target_feature_inline(
          self.path,
          &TargetFeatureFn {
            name: &name,
            line: node.sig.ident.span().start().line,
            is_private: is_private_visibility(&node.vis),
            inline_attribute,
          },
          self.diagnostics,
        );
      }
    }
    syn::visit::visit_item_fn(self, node);
  }

  fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
    if !has_cfg_test_attributes(&node.attrs) {
      let (has_target_feature, inline_attribute) = inspect_fn_attributes(&node.attrs);
      if has_target_feature {
        let name = node.sig.ident.to_string();
        validate_target_feature_inline(
          self.path,
          &TargetFeatureFn {
            name: &name,
            line: node.sig.ident.span().start().line,
            is_private: is_private_visibility(&node.vis),
            inline_attribute,
          },
          self.diagnostics,
        );
      }
    }
    syn::visit::visit_impl_item_fn(self, node);
  }

  fn visit_item_macro(&mut self, node: &'ast ItemMacro) {
    if !has_cfg_test_attributes(&node.attrs)
      && (inspect_fn_attributes(&node.attrs).0 || tokens_contain_target_feature(&node.mac.tokens))
    {
      push_macro_target_feature_diagnostic(self.path, node.span().start().line, self.diagnostics);
    }
    syn::visit::visit_item_macro(self, node);
  }

  fn visit_impl_item_macro(&mut self, node: &'ast ImplItemMacro) {
    if !has_cfg_test_attributes(&node.attrs)
      && (inspect_fn_attributes(&node.attrs).0 || tokens_contain_target_feature(&node.mac.tokens))
    {
      push_macro_target_feature_diagnostic(self.path, node.span().start().line, self.diagnostics);
    }
    syn::visit::visit_impl_item_macro(self, node);
  }

  fn visit_stmt_macro(&mut self, node: &'ast StmtMacro) {
    if !has_cfg_test_attributes(&node.attrs)
      && (inspect_fn_attributes(&node.attrs).0 || tokens_contain_target_feature(&node.mac.tokens))
    {
      push_macro_target_feature_diagnostic(self.path, node.span().start().line, self.diagnostics);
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

fn push_macro_target_feature_diagnostic(
  path: &RepoPath,
  line: usize,
  diagnostics: &mut Vec<Diagnostic>,
) {
  diagnostics.push(Diagnostic::error(
    path,
    line,
    "rust-target-feature-inline",
    "`#[target_feature]` functions must be direct `fn` items so inline boundaries are AST-verified."
      .to_owned(),
  ));
}

fn validate_target_feature_inline(
  path: &RepoPath,
  spec: &TargetFeatureFn<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  match spec.inline_attribute {
    InlineAttribute::Always => {
      diagnostics.push(Diagnostic::error(
        path,
        spec.line,
        "rust-target-feature-inline",
        format!("`#[target_feature]` function '{}' must not use `#[inline(always)]`.", spec.name),
      ));
    }
    InlineAttribute::Hint if !spec.is_private => {
      diagnostics.push(Diagnostic::error(
        path,
        spec.line,
        "rust-target-feature-inline",
        format!(
          "Cross-boundary `#[target_feature]` entrypoint '{}' must not carry `#[inline]`.",
          spec.name
        ),
      ));
    }
    InlineAttribute::None | InlineAttribute::Never if spec.is_private => {
      diagnostics.push(Diagnostic::error(
        path,
        spec.line,
        "rust-target-feature-inline",
        format!("Private `#[target_feature]` helper '{}' must carry `#[inline]`.", spec.name),
      ));
    }
    _ => {}
  }
}

fn attributes_have_must_use(attributes: &[Attribute]) -> bool {
  let mut found = false;
  for attribute in attributes {
    for_each_effective_meta(&attribute.meta, &mut |meta| {
      if meta.path().is_ident("must_use") {
        found = true;
      }
    });
  }
  found
}

fn inspect_fn_attributes(attributes: &[Attribute]) -> (bool, InlineAttribute) {
  let mut has_target_feature = false;
  let mut inline_attribute = InlineAttribute::None;
  for attribute in attributes {
    let (has_feature, inline_kind) = inspect_single_meta(&attribute.meta);
    has_target_feature |= has_feature;
    inline_attribute = merge_inline(inline_attribute, inline_kind);
  }
  (has_target_feature, inline_attribute)
}

fn inspect_single_meta(root: &Meta) -> (bool, InlineAttribute) {
  let mut has_target_feature = false;
  let mut inline_attribute = InlineAttribute::None;
  for_each_effective_meta(root, &mut |meta| {
    if meta.path().is_ident("target_feature") {
      has_target_feature = true;
    } else if meta.path().is_ident("inline") {
      let kind = match meta {
        Meta::List(list) => match list.tokens.to_string().trim() {
          "always" => InlineAttribute::Always,
          "never" => InlineAttribute::Never,
          _ => InlineAttribute::None,
        },
        Meta::Path(_) | Meta::NameValue(_) => InlineAttribute::Hint,
      };
      inline_attribute = merge_inline(inline_attribute, kind);
    }
  });
  (has_target_feature, inline_attribute)
}

const fn merge_inline(lhs: InlineAttribute, rhs: InlineAttribute) -> InlineAttribute {
  match (lhs, rhs) {
    (InlineAttribute::Always, _) | (_, InlineAttribute::Always) => InlineAttribute::Always,
    (InlineAttribute::Never, _) | (_, InlineAttribute::Never) => InlineAttribute::Never,
    (InlineAttribute::Hint, _) | (_, InlineAttribute::Hint) => InlineAttribute::Hint,
    (InlineAttribute::None, InlineAttribute::None) => InlineAttribute::None,
  }
}

fn is_private_visibility(visibility: &Visibility) -> bool {
  match visibility {
    Visibility::Inherited => true,
    Visibility::Restricted(restricted) => {
      restricted.path.is_ident("self") && restricted.in_token.is_none()
    }
    Visibility::Public(_) => false,
  }
}

fn extract_type_identifier(rust_type: &Type) -> Option<String> {
  match rust_type {
    Type::Path(type_path) => type_path.path.segments.last().map(|s| s.ident.to_string()),
    _ => None,
  }
}

#[cfg(test)]
#[path = "attributes_test.rs"]
mod tests;
