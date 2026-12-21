//! Rust inline-test, hermetic-test, signature, and body-hygiene gates.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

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
use crate::diagnostics::{Diagnostic, normalize_rel_path};
use crate::rules::rust_cfg::has_test_attr;
use crate::rules::{has_cfg_test_attrs, is_test_like_path, item_is_cfg_test};

pub(crate) type CrateMountMap = BTreeMap<String, BTreeMap<String, (String, usize)>>;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum RustFileTestKind {
  Prod,
  TestHelper,
  TestSuite,
}

pub(super) struct RustHygieneContext<'a> {
  pub(super) cfg: &'a TarskiConfig,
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
  rel: &str,
  parsed: &syn::File,
  ctx: &RustHygieneContext<'_>,
  mounted_paths_by_crate: &mut CrateMountMap,
  diags: &mut Vec<Diagnostic>,
) {
  let is_host_pkg =
    ctx.cfg.topology.host_packages.iter().any(|pkg| rel.starts_with(&format!("{pkg}/")));
  let role = match (is_host_pkg, ctx.test_kind) {
    (true, RustFileTestKind::TestSuite) => FileRole::HostTestSuite,
    (true, RustFileTestKind::TestHelper) => FileRole::HostTestHelper,
    (true, RustFileTestKind::Prod) => FileRole::HostProd,
    (false, RustFileTestKind::TestSuite) => FileRole::NonHostTestSuite,
    (false, RustFileTestKind::TestHelper) => FileRole::NonHostTestHelper,
    (false, RustFileTestKind::Prod)
      if classify_stratum(&ctx.cfg.targets, rel) == Some(Stratum::S1) =>
    {
      FileRole::S1LibProd
    }
    (false, RustFileTestKind::Prod) => FileRole::OtherProd,
  };
  let crate_key = crate_root_prefix(rel, ctx.crate_roots);

  let mut visitor = RustHygieneVisitor {
    rel,
    role,
    in_cfg_test_item: has_cfg_test_attrs(&parsed.attrs),
    in_inline_test_mod: false,
    fn_body_depth: 0,
    crate_key: &crate_key,
    mounted_paths_by_crate,
    diags,
  };
  visitor.visit_file(parsed);
}

struct RustHygieneVisitor<'a> {
  rel: &'a str,
  role: FileRole,
  in_cfg_test_item: bool,
  in_inline_test_mod: bool,
  fn_body_depth: usize,
  crate_key: &'a str,
  mounted_paths_by_crate: &'a mut CrateMountMap,
  diags: &'a mut Vec<Diagnostic>,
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
    let has_cfg_test = has_cfg_test_attrs(&node.attrs);
    let is_inline_test_mod = has_cfg_test && node.content.is_some();
    let line = node.ident.span().start().line;
    if !self.role.is_test_suite() && is_inline_test_mod {
      self.diags.push(Diagnostic::error(
        self.rel,
        line,
        "rust-no-inline-tests",
        format!(
          "Inline `#[cfg(test)] mod {} {{ ... }}` is forbidden; extract to a `<stem>_test.rs` sibling.",
          node.ident
        ),
      ));
    }
    let parent_dir = Path::new(self.rel)
      .parent()
      .map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
    if let Some(path_val) = extract_path_attr(&node.attrs) {
      let resolved = resolve_posix_join(&parent_dir, &path_val);
      if !self.in_test_scope() && !has_cfg_test && node.content.is_none() {
        check_prod_test_mod_mount(self.rel, line, &node.ident, &resolved, self.diags);
      }
      let crate_mounts = self.mounted_paths_by_crate.entry(self.crate_key.to_owned()).or_default();
      if let Some((first_file, first_line)) =
        crate_mounts.insert(resolved.clone(), (self.rel.to_owned(), line))
      {
        self.diags.push(Diagnostic::error(
          self.rel,
          line,
          "rust-duplicate-path-mount",
          format!(
            "Duplicate `#[path]` mount of '{resolved}' (already mounted at {first_file}:{first_line})."
          ),
        ));
      }
    } else if !self.in_test_scope() && !has_cfg_test && node.content.is_none() {
      let resolved = resolve_unattributed_mod_path(self.rel, &parent_dir, &node.ident);
      check_prod_test_mod_mount(self.rel, line, &node.ident, &resolved, self.diags);
    }
    let prev_cfg = self.in_cfg_test_item;
    let prev_inline = self.in_inline_test_mod;
    self.in_cfg_test_item = self.in_cfg_test_item || has_cfg_test;
    self.in_inline_test_mod = self.in_inline_test_mod || is_inline_test_mod;
    syn::visit::visit_item_mod(self, node);
    self.in_cfg_test_item = prev_cfg;
    self.in_inline_test_mod = prev_inline;
  }

  fn visit_item_fn(&mut self, node: &'ast ItemFn) {
    let name = node.sig.ident.to_string();
    let line = node.sig.ident.span().start().line;
    let is_test_fn = has_test_attr(&node.attrs);
    let has_cfg_test = has_cfg_test_attrs(&node.attrs);
    if !self.role.is_test_suite() && !self.in_inline_test_mod && is_test_fn {
      self.diags.push(Diagnostic::error(
        self.rel,
        line,
        "rust-no-inline-tests",
        format!(
          "Inline `#[test]` function '{name}' is forbidden in production module; extract to a `<stem>_test.rs` sibling."
        ),
      ));
    }
    if is_test_fn && name.starts_with("test_") {
      self.diags.push(Diagnostic::error(
        self.rel,
        line,
        "rust-test-name-prefix",
        format!("Redundant `test_` prefix on `#[test] fn {name}`; use `<subject>_<behavior>`."),
      ));
    }
    if !self.in_suite_scope() && !is_test_fn && !has_cfg_test {
      if self.fn_body_depth > 0 {
        self.diags.push(Diagnostic::error(
          self.rel,
          line,
          "no-nested-named-fns",
          format!(
            "Nested named `fn {name}` inside a function or method body is forbidden; lift to a private helper or use a closure."
          ),
        ));
      } else if is_module_public_vis(&node.vis) {
        check_rust_bool_params(self.rel, line, &name, &node.sig, self.diags);
      }
    }
    let prev_cfg = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item || has_cfg_test || is_test_fn;
    self.fn_body_depth += 1;
    syn::visit::visit_item_fn(self, node);
    self.fn_body_depth -= 1;
    self.in_cfg_test_item = prev_cfg;
  }

  fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
    let has_cfg_test = has_cfg_test_attrs(&node.attrs);
    if self.role == FileRole::S1LibProd && !self.in_test_scope() && !has_cfg_test {
      for impl_item in &node.items {
        if let Some((line, kind_desc)) = cfg_test_impl_item_info(impl_item) {
          self.diags.push(Diagnostic::error(
            self.rel,
            line,
            "rust-no-library-test-hooks",
            format!(
              "`#[cfg(test)]` {kind_desc} in non-host S1 library `impl`; move test helpers into `<stem>_test.rs` or exercise production APIs."
            ),
          ));
        }
      }
    }
    if !self.in_suite_scope() && !has_cfg_test && node.trait_.is_none() {
      for impl_item in &node.items {
        if let ImplItem::Fn(method) = impl_item
          && !has_cfg_test_attrs(&method.attrs)
          && is_module_public_vis(&method.vis)
        {
          let line = method.sig.ident.span().start().line;
          check_rust_bool_params(
            self.rel,
            line,
            &method.sig.ident.to_string(),
            &method.sig,
            self.diags,
          );
        }
      }
    }
    let prev_cfg = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item || has_cfg_test;
    syn::visit::visit_item_impl(self, node);
    self.in_cfg_test_item = prev_cfg;
  }

  fn visit_item_trait(&mut self, node: &'ast ItemTrait) {
    let has_cfg_test = has_cfg_test_attrs(&node.attrs);
    if !self.in_suite_scope() && !has_cfg_test && is_module_public_vis(&node.vis) {
      for item in &node.items {
        if let TraitItem::Fn(method) = item
          && !has_cfg_test_attrs(&method.attrs)
        {
          let line = method.sig.ident.span().start().line;
          check_rust_bool_params(
            self.rel,
            line,
            &format!("{}::{}", node.ident, method.sig.ident),
            &method.sig,
            self.diags,
          );
        }
      }
    }
    let prev_cfg = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item || has_cfg_test;
    syn::visit::visit_item_trait(self, node);
    self.in_cfg_test_item = prev_cfg;
  }

  fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
    let prev_cfg = self.in_cfg_test_item;
    self.in_cfg_test_item =
      self.in_cfg_test_item || has_cfg_test_attrs(&node.attrs) || has_test_attr(&node.attrs);
    self.fn_body_depth += 1;
    syn::visit::visit_impl_item_fn(self, node);
    self.fn_body_depth -= 1;
    self.in_cfg_test_item = prev_cfg;
  }

  fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
    let prev_cfg = self.in_cfg_test_item;
    self.in_cfg_test_item =
      self.in_cfg_test_item || has_cfg_test_attrs(&node.attrs) || has_test_attr(&node.attrs);
    if node.default.is_some() {
      self.fn_body_depth += 1;
      syn::visit::visit_trait_item_fn(self, node);
      self.fn_body_depth -= 1;
    } else {
      syn::visit::visit_trait_item_fn(self, node);
    }
    self.in_cfg_test_item = prev_cfg;
  }

  fn visit_field(&mut self, node: &'ast Field) {
    if self.role == FileRole::S1LibProd && !self.in_test_scope() && has_cfg_test_attrs(&node.attrs)
    {
      self.diags.push(Diagnostic::error(
        self.rel,
        node.span().start().line,
        "rust-no-library-test-hooks",
        "`#[cfg(test)]` field in non-host S1 library type; move test state into `<stem>_test.rs`.",
      ));
    }
    syn::visit::visit_field(self, node);
  }

  fn visit_variant(&mut self, node: &'ast Variant) {
    if self.role == FileRole::S1LibProd && !self.in_test_scope() && has_cfg_test_attrs(&node.attrs)
    {
      self.diags.push(Diagnostic::error(
        self.rel,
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
      self.diags.push(Diagnostic::error(
        self.rel,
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
      self.diags.push(Diagnostic::error(
        self.rel,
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
      self.diags.push(Diagnostic::error(
        self.rel,
        item_use.span().start().line,
        "rust-hermetic-test",
        "Non-hermetic `net` or `thread::sleep` import in library test outside `host_packages`.",
      ));
    }
    let prev_cfg = self.in_cfg_test_item;
    self.in_cfg_test_item = self.in_cfg_test_item || is_cfg_test;
    syn::visit::visit_item(self, node);
    self.in_cfg_test_item = prev_cfg;
  }
}

fn cfg_test_impl_item_info(impl_item: &ImplItem) -> Option<(usize, String)> {
  match impl_item {
    ImplItem::Fn(m) if has_cfg_test_attrs(&m.attrs) => {
      Some((m.sig.ident.span().start().line, format!("method '{}'", m.sig.ident)))
    }
    ImplItem::Const(c) if has_cfg_test_attrs(&c.attrs) => {
      Some((c.ident.span().start().line, format!("const '{}'", c.ident)))
    }
    ImplItem::Type(t) if has_cfg_test_attrs(&t.attrs) => {
      Some((t.ident.span().start().line, format!("type '{}'", t.ident)))
    }
    ImplItem::Macro(m) if has_cfg_test_attrs(&m.attrs) => {
      Some((m.span().start().line, "macro".to_owned()))
    }
    _ => None,
  }
}

fn extract_path_attr(attrs: &[Attribute]) -> Option<String> {
  for attr in attrs {
    if attr.path().is_ident("path")
      && let Ok(nv) = attr.meta.require_name_value()
      && let Expr::Lit(expr_lit) = &nv.value
      && let syn::Lit::Str(s) = &expr_lit.lit
    {
      return Some(s.value());
    }
  }
  None
}

fn resolve_unattributed_mod_path(rel: &str, parent_dir: &str, ident: &syn::Ident) -> String {
  let raw_ident = ident.to_string();
  let clean_ident = raw_ident.strip_prefix("r#").unwrap_or(&raw_ident);
  let file_name = Path::new(rel).file_name().and_then(|n| n.to_str()).unwrap_or_default();
  if matches!(file_name, "lib.rs" | "main.rs" | "mod.rs") {
    resolve_posix_join(parent_dir, &format!("{clean_ident}.rs"))
  } else {
    let stem_path = rel.strip_suffix(".rs").unwrap_or(rel);
    format!("{stem_path}/{clean_ident}.rs")
  }
}

fn check_prod_test_mod_mount(
  rel: &str,
  line: usize,
  ident: &syn::Ident,
  resolved: &str,
  diags: &mut Vec<Diagnostic>,
) {
  if is_test_like_path(resolved) {
    diags.push(Diagnostic::error(
      rel,
      line,
      "prod-test-exclusion",
      format!(
        "Production module mounts test path '{resolved}' via `mod {ident}` without `#[cfg(test)]`."
      ),
    ));
  }
}

fn crate_root_prefix(rel: &str, crate_roots: &BTreeSet<String>) -> String {
  crate_roots
    .iter()
    .filter(|dir| rel.starts_with(&format!("{dir}/")))
    .max_by_key(|dir| dir.len())
    .cloned()
    .unwrap_or_default()
}

fn is_non_hermetic_rust_path(path: &syn::Path) -> bool {
  let names: Vec<String> = path.segments.iter().map(|seg| seg.ident.to_string()).collect();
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

fn is_module_public_vis(vis: &Visibility) -> bool {
  match vis {
    Visibility::Public(_) => true,
    Visibility::Restricted(r) => !(r.path.is_ident("self") && r.in_token.is_none()),
    Visibility::Inherited => false,
  }
}

fn check_rust_bool_params(
  rel: &str,
  line: usize,
  name: &str,
  sig: &Signature,
  diags: &mut Vec<Diagnostic>,
) {
  let bool_count = sig
    .inputs
    .iter()
    .filter(|arg| matches!(arg, FnArg::Typed(pat_ty) if is_bare_bool_type(&pat_ty.ty)))
    .count();
  if bool_count >= 2 {
    diags.push(Diagnostic::error(
      rel,
      line,
      "no-ambiguous-bool-params",
      format!(
        "Module-public signature '{name}' has {bool_count} positional `bool` parameters; replace with an enum or named options struct."
      ),
    ));
  }
}

fn is_bare_bool_type(ty: &Type) -> bool {
  match ty {
    Type::Paren(paren) => is_bare_bool_type(&paren.elem),
    Type::Group(group) => is_bare_bool_type(&group.elem),
    Type::Path(type_path) => type_path.to_token_stream().to_string() == "bool",
    _ => false,
  }
}

#[cfg(test)]
#[path = "hygiene_test.rs"]
mod tests;
