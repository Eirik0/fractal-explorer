//! Single-parse Rust `identifier-subword` AST visitor checking repo-owned items, named fields,
//! generic parameters, `PatIdent` bindings, aliased `use` imports, and `proptest!` macro blocks.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::parse::{Parse, ParseStream};
use syn::visit::Visit;
use syn::{
  Block,
  ConstParam,
  Expr,
  Field,
  Ident,
  ImplItemConst,
  ImplItemFn,
  ImplItemType,
  ItemConst,
  ItemEnum,
  ItemFn,
  ItemForeignMod,
  ItemImpl,
  ItemMacro,
  ItemMod,
  ItemStatic,
  ItemStruct,
  ItemTrait,
  ItemTraitAlias,
  ItemType,
  ItemUnion,
  ItemUse,
  LifetimeParam,
  Pat,
  PatIdent,
  TraitItemConst,
  TraitItemFn,
  TraitItemType,
  TypeParam,
  UseTree,
  Variant,
};

use super::attribute_order::valid_byte_span;
use crate::config::TarskiConfig;
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::naming::CompiledNamingPolicy;

pub(super) fn check_rust_naming(
  path: &RepoPath,
  source: &str,
  file: &syn::File,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(policy) = CompiledNamingPolicy::for_path(&config.naming, path) else {
    return;
  };
  let mut visitor = RustNamingVisitor { source, policy, in_trait_impl: false, diagnostics };
  visitor.visit_file(file);
}

struct ProptestPattern(Pat);

impl Parse for ProptestPattern {
  fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
    Pat::parse_multi_with_leading_vert(input).map(Self)
  }
}

struct RustNamingVisitor<'a> {
  source: &'a str,
  policy: CompiledNamingPolicy<'a>,
  in_trait_impl: bool,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl RustNamingVisitor<'_> {
  fn check_use_renames(&mut self, tree: &UseTree) {
    match tree {
      UseTree::Path(path_node) => self.check_use_renames(&path_node.tree),
      UseTree::Rename(rename) => self.check_identifier(&rename.rename),
      UseTree::Group(group) => {
        for item in &group.items {
          self.check_use_renames(item);
        }
      }
      UseTree::Name(_) | UseTree::Glob(_) => {}
    }
  }

  fn visit_proptest_tokens(&mut self, tokens: &TokenStream) {
    let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let mut i = 0;
    while i < trees.len() {
      if let TokenTree::Ident(keyword) = &trees[i]
        && keyword == "fn"
        && let Some(TokenTree::Ident(fn_name)) = trees.get(i + 1)
      {
        self.check_identifier(fn_name);
        if let Some(TokenTree::Group(params_group)) = trees.get(i + 2)
          && params_group.delimiter() == Delimiter::Parenthesis
        {
          self.visit_proptest_params(&params_group.stream());
          if let Some(TokenTree::Group(body_group)) = trees.get(i + 3)
            && body_group.delimiter() == Delimiter::Brace
          {
            let block_stream = TokenStream::from(TokenTree::Group(body_group.clone()));
            if let Ok(block) = syn::parse2::<Block>(block_stream) {
              self.visit_block(&block);
            }
            i += 4;
            continue;
          }
        }
      }
      if let TokenTree::Group(group) = &trees[i] {
        self.visit_proptest_tokens(&group.stream());
      }
      i += 1;
    }
  }

  fn visit_proptest_params(&mut self, stream: &TokenStream) {
    let trees: Vec<TokenTree> = stream.clone().into_iter().collect();
    for param_slice in trees.split(is_comma_punct) {
      let Some(in_index) =
        param_slice.iter().position(|tree| matches!(tree, TokenTree::Ident(word) if word == "in"))
      else {
        continue;
      };
      let pattern_stream: TokenStream = param_slice[..in_index].iter().cloned().collect();
      if let Ok(ProptestPattern(pattern)) = syn::parse2::<ProptestPattern>(pattern_stream) {
        self.visit_pat(&pattern);
      }
      let strategy_stream: TokenStream = param_slice[in_index + 1..].iter().cloned().collect();
      if let Ok(strategy_expression) = syn::parse2::<Expr>(strategy_stream) {
        self.visit_expr(&strategy_expression);
      }
    }
  }

  fn check_identifier(&mut self, identifier: &Ident) {
    let raw = identifier.to_string();
    let span = valid_byte_span(self.source, identifier.span().byte_range());
    let line = identifier.span().start().line.max(1);
    self.policy.check_identifier(line, span, &raw, self.diagnostics);
  }
}

impl<'ast> Visit<'ast> for RustNamingVisitor<'_> {
  fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
    self.check_identifier(&node.ident);
    syn::visit::visit_item_struct(self, node);
  }

  fn visit_item_enum(&mut self, node: &'ast ItemEnum) {
    self.check_identifier(&node.ident);
    syn::visit::visit_item_enum(self, node);
  }

  fn visit_variant(&mut self, node: &'ast Variant) {
    self.check_identifier(&node.ident);
    syn::visit::visit_variant(self, node);
  }

  fn visit_item_union(&mut self, node: &'ast ItemUnion) {
    self.check_identifier(&node.ident);
    syn::visit::visit_item_union(self, node);
  }

  fn visit_item_trait(&mut self, node: &'ast ItemTrait) {
    self.check_identifier(&node.ident);
    syn::visit::visit_item_trait(self, node);
  }

  fn visit_item_trait_alias(&mut self, node: &'ast ItemTraitAlias) {
    self.check_identifier(&node.ident);
    syn::visit::visit_item_trait_alias(self, node);
  }

  fn visit_item_type(&mut self, node: &'ast ItemType) {
    self.check_identifier(&node.ident);
    syn::visit::visit_item_type(self, node);
  }

  fn visit_item_const(&mut self, node: &'ast ItemConst) {
    self.check_identifier(&node.ident);
    syn::visit::visit_item_const(self, node);
  }

  fn visit_item_static(&mut self, node: &'ast ItemStatic) {
    self.check_identifier(&node.ident);
    syn::visit::visit_item_static(self, node);
  }

  fn visit_item_fn(&mut self, node: &'ast ItemFn) {
    self.check_identifier(&node.sig.ident);
    syn::visit::visit_item_fn(self, node);
  }

  fn visit_item_mod(&mut self, node: &'ast ItemMod) {
    self.check_identifier(&node.ident);
    syn::visit::visit_item_mod(self, node);
  }

  fn visit_item_foreign_mod(&mut self, _node: &'ast ItemForeignMod) {}

  fn visit_item_use(&mut self, node: &'ast ItemUse) {
    self.check_use_renames(&node.tree);
  }

  fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
    let previous = self.in_trait_impl;
    self.in_trait_impl = node.trait_.is_some();
    syn::visit::visit_item_impl(self, node);
    self.in_trait_impl = previous;
  }

  fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
    if !self.in_trait_impl {
      self.check_identifier(&node.sig.ident);
    }
    syn::visit::visit_impl_item_fn(self, node);
  }

  fn visit_impl_item_const(&mut self, node: &'ast ImplItemConst) {
    if !self.in_trait_impl {
      self.check_identifier(&node.ident);
    }
    syn::visit::visit_impl_item_const(self, node);
  }

  fn visit_impl_item_type(&mut self, node: &'ast ImplItemType) {
    if !self.in_trait_impl {
      self.check_identifier(&node.ident);
    }
    syn::visit::visit_impl_item_type(self, node);
  }

  fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
    self.check_identifier(&node.sig.ident);
    syn::visit::visit_trait_item_fn(self, node);
  }

  fn visit_trait_item_const(&mut self, node: &'ast TraitItemConst) {
    self.check_identifier(&node.ident);
    syn::visit::visit_trait_item_const(self, node);
  }

  fn visit_trait_item_type(&mut self, node: &'ast TraitItemType) {
    self.check_identifier(&node.ident);
    syn::visit::visit_trait_item_type(self, node);
  }

  fn visit_field(&mut self, node: &'ast Field) {
    if let Some(identifier) = &node.ident {
      self.check_identifier(identifier);
    }
    syn::visit::visit_field(self, node);
  }

  fn visit_type_param(&mut self, node: &'ast TypeParam) {
    self.check_identifier(&node.ident);
    syn::visit::visit_type_param(self, node);
  }

  fn visit_const_param(&mut self, node: &'ast ConstParam) {
    self.check_identifier(&node.ident);
    syn::visit::visit_const_param(self, node);
  }

  fn visit_lifetime_param(&mut self, node: &'ast LifetimeParam) {
    self.check_identifier(&node.lifetime.ident);
    syn::visit::visit_lifetime_param(self, node);
  }

  fn visit_pat_ident(&mut self, node: &'ast PatIdent) {
    self.check_identifier(&node.ident);
    syn::visit::visit_pat_ident(self, node);
  }

  fn visit_item_macro(&mut self, node: &'ast ItemMacro) {
    if let Some(identifier) = &node.ident {
      self.check_identifier(identifier);
    }
    if node.mac.path.segments.last().is_some_and(|segment| segment.ident == "proptest") {
      self.visit_proptest_tokens(&node.mac.tokens);
    }
    syn::visit::visit_item_macro(self, node);
  }
}

fn is_comma_punct(tree: &TokenTree) -> bool {
  matches!(tree, TokenTree::Punct(punct) if punct.as_char() == ',')
}

#[cfg(test)]
#[path = "naming_test.rs"]
mod tests;
