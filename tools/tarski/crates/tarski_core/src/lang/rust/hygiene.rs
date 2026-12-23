//! Rust inline-test, hermetic-test, signature, and body-hygiene gates.

use std::collections::{BTreeMap, BTreeSet};

use quote::ToTokens;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{
  Attribute,
  Expr,
  Field,
  FnArg,
  ImplItem,
  ImplItemFn,
  Item,
  ItemFn,
  ItemImpl,
  ItemMod,
  ItemTrait,
  Signature,
  TraitItem,
  TraitItemFn,
  Type,
  Variant,
  Visibility,
};

use crate::config::{Stratum, TarskiConfig, classify_stratum, resolve_posix_join};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::test_attributes::has_test_attribute;
use crate::rules::{
  RULE_NO_AMBIGUOUS_BOOL_PARAMS,
  RULE_NO_NESTED_NAMED_FNS,
  RULE_PROD_TEST_EXCLUSION,
  has_cfg_test_attributes,
  is_test_like_path,
  item_is_cfg_test,
};

pub(crate) type CrateMountMap = BTreeMap<String, BTreeMap<String, (RepoPath, usize)>>;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum RustFileTestKind {
  Prod,
  TestHelper,
  TestSuite,
}

pub(super) struct RustHygieneContext<'a> {
  pub(super) config: &'a TarskiConfig,
  pub(super) crate_roots: &'a BTreeSet<String>,
  pub(super) test_kind: RustFileTestKind,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum FileRole {
  HostProd,
  HostTestHelper,
  HostTestSuite,
  S1LibProd,
  OtherProd,
  NonHostTestHelper,
  NonHostTestSuite,
}

impl FileRole {
  const fn is_test_file(self) -> bool {
    matches!(
      self,
      Self::HostTestHelper | Self::HostTestSuite | Self::NonHostTestHelper | Self::NonHostTestSuite
    )
  }

  const fn is_test_suite(self) -> bool {
    matches!(self, Self::HostTestSuite | Self::NonHostTestSuite)
  }

  const fn is_host(self) -> bool {
    matches!(self, Self::HostProd | Self::HostTestHelper | Self::HostTestSuite)
  }
}

pub(super) fn check_rust_ast_hygiene(
  path: &RepoPath,
  parsed: &syn::File,
  context: &RustHygieneContext<'_>,
  mounted_paths_by_crate: &mut CrateMountMap,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let is_host_package = context
    .config
    .topology
    .host_packages
    .iter()
    .any(|package| path.as_str().starts_with(&format!("{package}/")));
  let role = match (is_host_package, context.test_kind) {
    (true, RustFileTestKind::TestSuite) => FileRole::HostTestSuite,
    (true, RustFileTestKind::TestHelper) => FileRole::HostTestHelper,
    (true, RustFileTestKind::Prod) => FileRole::HostProd,
    (false, RustFileTestKind::TestSuite) => FileRole::NonHostTestSuite,
    (false, RustFileTestKind::TestHelper) => FileRole::NonHostTestHelper,
    (false, RustFileTestKind::Prod)
      if classify_stratum(&context.config.targets, path.as_str()) == Some(Stratum::S1) =>
    {
      FileRole::S1LibProd
    }
    (false, RustFileTestKind::Prod) => FileRole::OtherProd,
  };
  let crate_key = crate_root_prefix(path.as_str(), context.crate_roots);

  let mut visitor = RustHygieneVisitor {
    path,
    role,
    in_cfg_test_item: has_cfg_test_attributes(&parsed.attrs),
    in_inline_test_mod: false,
    fn_body_depth: 0,
    crate_key: &crate_key,
    mounted_paths_by_crate,
    diagnostics,
  };
  visitor.visit_file(parsed);
}

struct RustHygieneVisitor<'a> {
  path: &'a RepoPath,
  role: FileRole,
  in_cfg_test_item: bool,
  in_inline_test_mod: bool,
  fn_body_depth: usize,
  crate_key: &'a str,
  mounted_paths_by_crate: &'a mut CrateMountMap,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl RustHygieneVisitor<'_> {
  const fn in_test_scope(&self) -> bool {
    self.role.is_test_file() || self.in_cfg_test_item
  }

  const fn in_suite_scope(&self) -> bool {
    self.role.is_test_suite() || self.in_cfg_test_item
  }
}

impl<'ast> Visit<'ast> for RustHygieneVisitor<'_> {
  fn visit_item_mod(&mut self, node: &'ast ItemMod) {
    let has_cfg_test = has_cfg_test_attributes(&node.attrs);
    let is_inline_test_mod = has_cfg_test && node.content.is_some();
    let line = node.ident.span().start().line;
    if !self.role.is_test_suite() && is_inline_test_mod {
      self.diagnostics.push(Diagnostic::error(
        self.path,
        line,
        "rust-no-inline-tests",
        format!(
          "Inline `#[cfg(test)] mod {} {{ ... }}` is forbidden; extract to a `<stem>_test.rs` sibling.",
          node.ident
        ),
      ));
    }
    let parent_dir = self.path.parent_dir();
    if let Some(path_value) = extract_path_attribute(&node.attrs) {
      let resolved = resolve_posix_join(parent_dir, &path_value);
      if !self.in_test_scope() && !has_cfg_test && node.content.is_none() {
        check_prod_test_mod_mount(self.path, line, &node.ident, &resolved, self.diagnostics);
      }
      let crate_mounts = self.mounted_paths_by_crate.entry(self.crate_key.to_owned()).or_default();
      if let Some((first_file, first_line)) =
        crate_mounts.insert(resolved.clone(), (self.path.clone(), line))
      {
        self.diagnostics.push(Diagnostic::error(
          self.path,
          line,
          "rust-duplicate-path-mount",
          format!(
            "Duplicate `#[path]` mount of '{resolved}' (already mounted at {first_file}:{first_line})."
          ),
        ));
      }
    } else if !self.in_test_scope() && !has_cfg_test && node.content.is_none() {
      let resolved = resolve_unattributed_mod_path(self.path, parent_dir, &node.ident);
      check_prod_test_mod_mount(self.path, line, &node.ident, &resolved, self.diagnostics);
    }
    let previous_in_cfg_test = self.in_cfg_test_item;
    let previous_in_inline = self.in_inline_test_mod;
    self.in_cfg_test_item = self.in_cfg_test_item || has_cfg_test;
    self.in_inline_test_mod = self.in_inline_test_mod || is_inline_test_mod;
    syn::visit::visit_item_mod(self, node);
    self.in_cfg_test_item = previous_in_cfg_test;
    self.in_inline_test_mod = previous_in_inline;
  }

  fn visit_item_fn(&mut self, node: &'ast ItemFn) {
    let name = node.sig.ident.to_string();
    let line = node.sig.ident.span().start().line;
    let is_test_fn = has_test_attribute(&node.attrs);
    let has_cfg_test = has_cfg_test_attributes(&node.attrs);
    if !self.role.is_test_suite() && !self.in_inline_test_mod && is_test_fn {
      self.diagnostics.push(Diagnostic::error(
        self.path,
        line,
        "rust-no-inline-tests",
        format!(
          "Inline `#[test]` function '{name}' is forbidden in production module; extract to a `<stem>_test.rs` sibling."
        ),
      ));
    }
    if is_test_fn && name.starts_with("test_") {
      self.diagnostics.push(Diagnostic::error(
        self.path,
        line,
        "rust-test-name-prefix",
        format!("Redundant `test_` prefix on `#[test] fn {name}`; use `<subject>_<behavior>`."),
      ));
    }
    if !self.in_suite_scope() && !is_test_fn && !has_cfg_test {
      if self.fn_body_depth > 0 {
        self.diagnostics.push(Diagnostic::error(
          self.path,
          line,
          RULE_NO_NESTED_NAMED_FNS,
          format!(
            "Nested named `fn {name}` inside a function or method body is forbidden; lift to a private helper or use a closure."
          ),
        ));
      } else if is_module_public_visibility(&node.vis) {
        check_rust_bool_params(self.path, line, &name, &node.sig, self.diagnostics);
      }
    }
    let previous_in_cfg_test = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item || has_cfg_test || is_test_fn;
    self.fn_body_depth += 1;
    syn::visit::visit_item_fn(self, node);
    self.fn_body_depth -= 1;
    self.in_cfg_test_item = previous_in_cfg_test;
  }

  fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
    let has_cfg_test = has_cfg_test_attributes(&node.attrs);
    if self.role == FileRole::S1LibProd && !self.in_test_scope() && !has_cfg_test {
      for impl_item in &node.items {
        if let Some((line, kind_label)) = cfg_test_impl_item_info(impl_item) {
          self.diagnostics.push(Diagnostic::error(
            self.path,
            line,
            "rust-no-library-test-hooks",
            format!(
              "`#[cfg(test)]` {kind_label} in non-host S1 library `impl`; move test helpers into `<stem>_test.rs` or exercise production APIs."
            ),
          ));
        }
      }
    }
    if !self.in_suite_scope() && !has_cfg_test && node.trait_.is_none() {
      for impl_item in &node.items {
        if let ImplItem::Fn(method) = impl_item
          && !has_cfg_test_attributes(&method.attrs)
          && is_module_public_visibility(&method.vis)
        {
          let line = method.sig.ident.span().start().line;
          check_rust_bool_params(
            self.path,
            line,
            &method.sig.ident.to_string(),
            &method.sig,
            self.diagnostics,
          );
        }
      }
    }
    let previous_in_cfg_test = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item || has_cfg_test;
    syn::visit::visit_item_impl(self, node);
    self.in_cfg_test_item = previous_in_cfg_test;
  }

  fn visit_item_trait(&mut self, node: &'ast ItemTrait) {
    let has_cfg_test = has_cfg_test_attributes(&node.attrs);
    if !self.in_suite_scope() && !has_cfg_test && is_module_public_visibility(&node.vis) {
      for item in &node.items {
        if let TraitItem::Fn(method) = item
          && !has_cfg_test_attributes(&method.attrs)
        {
          let line = method.sig.ident.span().start().line;
          check_rust_bool_params(
            self.path,
            line,
            &format!("{}::{}", node.ident, method.sig.ident),
            &method.sig,
            self.diagnostics,
          );
        }
      }
    }
    let previous_in_cfg_test = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item || has_cfg_test;
    syn::visit::visit_item_trait(self, node);
    self.in_cfg_test_item = previous_in_cfg_test;
  }

  fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
    let previous_in_cfg_test = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item
      || has_cfg_test_attributes(&node.attrs)
      || has_test_attribute(&node.attrs);
    self.fn_body_depth += 1;
    syn::visit::visit_impl_item_fn(self, node);
    self.fn_body_depth -= 1;
    self.in_cfg_test_item = previous_in_cfg_test;
  }

  fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
    let previous_in_cfg_test = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item
      || has_cfg_test_attributes(&node.attrs)
      || has_test_attribute(&node.attrs);
    if node.default.is_some() {
      self.fn_body_depth += 1;
      syn::visit::visit_trait_item_fn(self, node);
      self.fn_body_depth -= 1;
    } else {
      syn::visit::visit_trait_item_fn(self, node);
    }
    self.in_cfg_test_item = previous_in_cfg_test;
  }

  fn visit_field(&mut self, node: &'ast Field) {
    if self.role == FileRole::S1LibProd
      && !self.in_test_scope()
      && has_cfg_test_attributes(&node.attrs)
    {
      self.diagnostics.push(Diagnostic::error(
        self.path,
        node.span().start().line,
        "rust-no-library-test-hooks",
        "`#[cfg(test)]` field in non-host S1 library type; move test state into `<stem>_test.rs`.",
      ));
    }
    syn::visit::visit_field(self, node);
  }

  fn visit_variant(&mut self, node: &'ast Variant) {
    if self.role == FileRole::S1LibProd
      && !self.in_test_scope()
      && has_cfg_test_attributes(&node.attrs)
    {
      self.diagnostics.push(Diagnostic::error(
        self.path,
        node.ident.span().start().line,
        "rust-no-library-test-hooks",
        "`#[cfg(test)]` enum variant in non-host S1 library type; move test state into `<stem>_test.rs`.",
      ));
    }
    syn::visit::visit_variant(self, node);
  }

  fn visit_path(&mut self, node: &'ast syn::Path) {
    if self.in_test_scope() && !self.role.is_host() && is_non_hermetic_rust_path(node) {
      let line = node.span().start().line;
      self.diagnostics.push(Diagnostic::error(
        self.path,
        line,
        "rust-hermetic-test",
        "Non-hermetic network or thread-sleep call in library test outside `host_packages`.",
      ));
    }
    syn::visit::visit_path(self, node);
  }

  fn visit_item(&mut self, node: &'ast Item) {
    let is_cfg_test = item_is_cfg_test(node);
    if self.role == FileRole::S1LibProd
      && !self.in_test_scope()
      && !matches!(node, Item::Mod(_))
      && is_cfg_test
    {
      self.diagnostics.push(Diagnostic::error(
        self.path,
        node.span().start().line,
        "rust-no-library-test-hooks",
        "`#[cfg(test)]` item in non-host S1 library module; move test helpers into `<stem>_test.rs` or exercise production APIs.",
      ));
    }
    if let Item::Use(item_use) = node
      && (self.in_test_scope() || is_cfg_test)
      && !self.role.is_host()
      && use_tree_has_non_hermetic(&item_use.tree)
    {
      self.diagnostics.push(Diagnostic::error(
        self.path,
        item_use.span().start().line,
        "rust-hermetic-test",
        "Non-hermetic `net` or `thread::sleep` import in library test outside `host_packages`.",
      ));
    }
    let previous_in_cfg_test = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item || is_cfg_test;
    syn::visit::visit_item(self, node);
    self.in_cfg_test_item = previous_in_cfg_test;
  }
}

fn cfg_test_impl_item_info(impl_item: &ImplItem) -> Option<(usize, String)> {
  match impl_item {
    ImplItem::Fn(m) if has_cfg_test_attributes(&m.attrs) => {
      Some((m.sig.ident.span().start().line, format!("method '{}'", m.sig.ident)))
    }
    ImplItem::Const(c) if has_cfg_test_attributes(&c.attrs) => {
      Some((c.ident.span().start().line, format!("const '{}'", c.ident)))
    }
    ImplItem::Type(t) if has_cfg_test_attributes(&t.attrs) => {
      Some((t.ident.span().start().line, format!("type '{}'", t.ident)))
    }
    ImplItem::Macro(m) if has_cfg_test_attributes(&m.attrs) => {
      Some((m.span().start().line, "macro".to_owned()))
    }
    _ => None,
  }
}

fn extract_path_attribute(attributes: &[Attribute]) -> Option<String> {
  for attribute in attributes {
    if attribute.path().is_ident("path")
      && let Ok(name_value) = attribute.meta.require_name_value()
      && let Expr::Lit(expression_literal) = &name_value.value
      && let syn::Lit::Str(s) = &expression_literal.lit
    {
      return Some(s.value());
    }
  }
  None
}

fn resolve_unattributed_mod_path(
  path: &RepoPath,
  parent_dir: &str,
  identifier: &syn::Ident,
) -> String {
  let raw_identifier = identifier.to_string();
  let clean_identifier = raw_identifier.strip_prefix("r#").unwrap_or(&raw_identifier);
  if matches!(path.file_name(), "lib.rs" | "main.rs" | "mod.rs") {
    resolve_posix_join(parent_dir, &format!("{clean_identifier}.rs"))
  } else {
    let stem_path = path.as_str().strip_suffix(".rs").unwrap_or(path.as_str());
    format!("{stem_path}/{clean_identifier}.rs")
  }
}

fn check_prod_test_mod_mount(
  path: &RepoPath,
  line: usize,
  identifier: &syn::Ident,
  resolved: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if is_test_like_path(resolved) {
    diagnostics.push(Diagnostic::error(
      path,
      line,
      RULE_PROD_TEST_EXCLUSION,
      format!(
        "Production module mounts test path '{resolved}' via `mod {identifier}` without `#[cfg(test)]`."
      ),
    ));
  }
}

fn crate_root_prefix(path: &str, crate_roots: &BTreeSet<String>) -> String {
  crate_roots
    .iter()
    .filter(|dir| path.starts_with(&format!("{dir}/")))
    .max_by_key(|dir| dir.len())
    .cloned()
    .unwrap_or_default()
}

fn is_non_hermetic_rust_path(path: &syn::Path) -> bool {
  let names: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
  names.windows(2).any(|window| {
    (matches!(window[0].as_str(), "std" | "tokio") && window[1] == "net")
      || (matches!(window[0].as_str(), "thread" | "time") && window[1] == "sleep")
  })
}

fn use_tree_has_non_hermetic(tree: &syn::UseTree) -> bool {
  use_tree_walk(tree, &mut Vec::new())
}

fn use_tree_walk(tree: &syn::UseTree, prefix: &mut Vec<String>) -> bool {
  match tree {
    syn::UseTree::Path(p) => {
      prefix.push(p.ident.to_string());
      let hit = prefix_is_non_hermetic(prefix) || use_tree_walk(&p.tree, prefix);
      prefix.pop();
      hit
    }
    syn::UseTree::Name(n) => {
      prefix.push(n.ident.to_string());
      let hit = prefix_is_non_hermetic(prefix);
      prefix.pop();
      hit
    }
    syn::UseTree::Rename(r) => {
      prefix.push(r.ident.to_string());
      let hit = prefix_is_non_hermetic(prefix);
      prefix.pop();
      hit
    }
    syn::UseTree::Group(g) => g.items.iter().any(|child| use_tree_walk(child, prefix)),
    syn::UseTree::Glob(_) => prefix_is_non_hermetic(prefix),
  }
}

fn prefix_is_non_hermetic(segments: &[String]) -> bool {
  segments.windows(2).any(|w| {
    (matches!(w[0].as_str(), "std" | "tokio") && w[1] == "net")
      || (w[0] == "thread" && w[1] == "sleep")
      || (w[0] == "time" && w[1] == "sleep" && segments.first().is_some_and(|f| f == "tokio"))
  })
}

fn is_module_public_visibility(visibility: &Visibility) -> bool {
  match visibility {
    Visibility::Public(_) => true,
    Visibility::Restricted(r) => !(r.path.is_ident("self") && r.in_token.is_none()),
    Visibility::Inherited => false,
  }
}

fn check_rust_bool_params(
  path: &RepoPath,
  line: usize,
  name: &str,
  signature: &Signature,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let bool_count = signature
    .inputs
    .iter()
    .filter(|arg| matches!(arg, FnArg::Typed(pat_type) if is_bare_bool_type(&pat_type.ty)))
    .count();
  if bool_count >= 2 {
    diagnostics.push(Diagnostic::error(
      path,
      line,
      RULE_NO_AMBIGUOUS_BOOL_PARAMS,
      format!(
        "Module-public signature '{name}' has {bool_count} positional `bool` parameters; replace with an enum or named options struct."
      ),
    ));
  }
}

fn is_bare_bool_type(rust_type: &Type) -> bool {
  match rust_type {
    Type::Paren(paren) => is_bare_bool_type(&paren.elem),
    Type::Group(group) => is_bare_bool_type(&group.elem),
    Type::Path(type_path) => type_path.to_token_stream().to_string() == "bool",
    _ => false,
  }
}

#[cfg(test)]
#[path = "hygiene_test.rs"]
mod tests;
