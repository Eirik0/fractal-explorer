//! Rust production safety rules: `rust-extern-c-no-panic`, `rust-no-string-error`, and
//! `rust-redact-debug-secrets`.

use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{
  Abi,
  AttrStyle,
  Attribute,
  ExprMethodCall,
  Fields,
  GenericArgument,
  ImplItemFn,
  ImplItemType,
  Item,
  ItemEnum,
  ItemFn,
  ItemMod,
  ItemStruct,
  Macro,
  Meta,
  Path,
  PathArguments,
  ReturnType,
  Signature,
  Token,
  TraitItemFn,
  TraitItemType,
  Type,
  TypePath,
};

use super::attr_order::valid_byte_span;
use crate::diagnostics::Diagnostic;
use crate::rules::rust_cfg::{cfg_meta_requires_test, has_test_attr};
use crate::rules::text_fix::SourceLineCtx;
use crate::rules::{has_cfg_test_attrs, item_is_cfg_test};

const SECRET_SINGLE_SEGMENTS: &[&str] = &[
  "bearer",
  "cookie",
  "cookies",
  "credential",
  "credentials",
  "passwd",
  "password",
  "passwords",
  "secret",
  "secrets",
];

const SECRET_KEY_PREFIXES: &[&str] = &["access", "api", "private"];

const SECRET_TOKEN_PREFIXES: &[&str] =
  &["access", "auth", "bearer", "csrf", "dev", "health", "id", "launch", "refresh", "session"];

pub(super) fn check_rust_safety(
  ctx: &SourceLineCtx<'_>,
  parsed: &syn::File,
  diags: &mut Vec<Diagnostic>,
) {
  let mut visitor =
    RustSafetyVisitor { ctx, in_test_scope: false, in_extern_no_panic: false, diags };
  visitor.visit_file(parsed);
}

struct RustSafetyVisitor<'a> {
  ctx: &'a SourceLineCtx<'a>,
  in_test_scope: bool,
  in_extern_no_panic: bool,
  diags: &'a mut Vec<Diagnostic>,
}

impl RustSafetyVisitor<'_> {
  fn visit_fn_like(
    &mut self,
    attrs: &[Attribute],
    sig: &Signature,
    has_body: bool,
    walk: impl FnOnce(&mut Self),
  ) {
    let prev_scope = self.in_test_scope;
    let prev_extern = self.in_extern_no_panic;
    let is_test = has_cfg_test_attrs(attrs) || has_test_attr(attrs);
    self.in_test_scope = self.in_test_scope || is_test;
    if !self.in_test_scope {
      check_return_type_for_string_error(self.ctx, &sig.output, self.diags);
    }
    self.in_extern_no_panic =
      !self.in_test_scope && has_body && is_non_unwinding_extern_abi(sig.abi.as_ref());
    walk(self);
    self.in_test_scope = prev_scope;
    self.in_extern_no_panic = prev_extern;
  }
}

impl<'ast> Visit<'ast> for RustSafetyVisitor<'_> {
  fn visit_item(&mut self, node: &'ast Item) {
    let prev_scope = self.in_test_scope;
    self.in_test_scope = self.in_test_scope || item_is_cfg_test(node);
    syn::visit::visit_item(self, node);
    self.in_test_scope = prev_scope;
  }

  fn visit_item_mod(&mut self, node: &'ast ItemMod) {
    let prev_scope = self.in_test_scope;
    let prev_extern = self.in_extern_no_panic;
    self.in_test_scope = self.in_test_scope || has_cfg_test_attrs(&node.attrs);
    self.in_extern_no_panic = false;
    syn::visit::visit_item_mod(self, node);
    self.in_test_scope = prev_scope;
    self.in_extern_no_panic = prev_extern;
  }

  fn visit_item_fn(&mut self, node: &'ast ItemFn) {
    self.visit_fn_like(&node.attrs, &node.sig, true, |visitor| {
      syn::visit::visit_item_fn(visitor, node);
    });
  }

  fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
    self.visit_fn_like(&node.attrs, &node.sig, true, |visitor| {
      syn::visit::visit_impl_item_fn(visitor, node);
    });
  }

  fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
    self.visit_fn_like(&node.attrs, &node.sig, node.default.is_some(), |visitor| {
      syn::visit::visit_trait_item_fn(visitor, node);
    });
  }

  fn visit_impl_item_type(&mut self, node: &'ast ImplItemType) {
    if !self.in_test_scope
      && !has_cfg_test_attrs(&node.attrs)
      && node.ident == "Error"
      && is_string_or_str_ref(&node.ty)
    {
      emit_string_error_diag(self.ctx, &node.ty, "associated `type Error`", self.diags);
    }
    syn::visit::visit_impl_item_type(self, node);
  }

  fn visit_trait_item_type(&mut self, node: &'ast TraitItemType) {
    if !self.in_test_scope
      && !has_cfg_test_attrs(&node.attrs)
      && node.ident == "Error"
      && let Some((_, ty)) = &node.default
      && is_string_or_str_ref(ty)
    {
      emit_string_error_diag(self.ctx, ty, "associated `type Error`", self.diags);
    }
    syn::visit::visit_trait_item_type(self, node);
  }

  fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
    if !self.in_test_scope && !has_cfg_test_attrs(&node.attrs) && has_prod_debug_derive(&node.attrs)
    {
      check_fields_for_debug_secrets(self.ctx, &node.ident.to_string(), &node.fields, self.diags);
    }
    syn::visit::visit_item_struct(self, node);
  }

  fn visit_item_enum(&mut self, node: &'ast ItemEnum) {
    if !self.in_test_scope && !has_cfg_test_attrs(&node.attrs) && has_prod_debug_derive(&node.attrs)
    {
      let enum_name = node.ident.to_string();
      for variant in &node.variants {
        if !has_cfg_test_attrs(&variant.attrs) {
          let label = format!("{enum_name}::{}", variant.ident);
          check_fields_for_debug_secrets(self.ctx, &label, &variant.fields, self.diags);
        }
      }
    }
    syn::visit::visit_item_enum(self, node);
  }

  fn visit_macro(&mut self, node: &'ast Macro) {
    if self.in_extern_no_panic && !self.in_test_scope && is_panicking_macro_path(&node.path) {
      let macro_name = path_display(&node.path);
      let line = node.path.span().start().line.max(1);
      let mut diag = Diagnostic::error(
        self.ctx.rel,
        line,
        "rust-extern-c-no-panic",
        format!(
          "Panicking macro `{macro_name}!` is forbidden inside non-unwinding `extern` function bodies."
        ),
      );
      if let Some(sp) = valid_byte_span(self.ctx.source, node.path.span().byte_range()) {
        diag = diag.with_span(sp);
      }
      self.diags.push(diag);
    }
    syn::visit::visit_macro(self, node);
  }

  fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
    if self.in_extern_no_panic && !self.in_test_scope {
      let method = node.method.to_string();
      if matches!(method.as_str(), "unwrap" | "expect" | "unwrap_err" | "expect_err") {
        let line = node.method.span().start().line.max(1);
        let mut diag = Diagnostic::error(
          self.ctx.rel,
          line,
          "rust-extern-c-no-panic",
          format!(
            "Panicking call `.{method}()` is forbidden inside non-unwinding `extern` function bodies."
          ),
        );
        if let Some(sp) = valid_byte_span(self.ctx.source, node.method.span().byte_range()) {
          diag = diag.with_span(sp);
        }
        self.diags.push(diag);
      }
    }
    syn::visit::visit_expr_method_call(self, node);
  }
}

struct ReturnTypeStringErrorVisitor<'a> {
  ctx: &'a SourceLineCtx<'a>,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for ReturnTypeStringErrorVisitor<'_> {
  fn visit_type_path(&mut self, node: &'ast TypePath) {
    if node.qself.is_none()
      && let Some(err_ty) = extract_string_error_from_result_path(&node.path)
    {
      emit_string_error_diag(self.ctx, err_ty, "`Result` error type", self.diags);
    }
    syn::visit::visit_type_path(self, node);
  }
}

fn check_return_type_for_string_error(
  ctx: &SourceLineCtx<'_>,
  output: &ReturnType,
  diags: &mut Vec<Diagnostic>,
) {
  if let ReturnType::Type(_, ty) = output {
    let mut visitor = ReturnTypeStringErrorVisitor { ctx, diags };
    visitor.visit_type(ty);
  }
}

fn extract_string_error_from_result_path(path: &Path) -> Option<&Type> {
  if !is_result_path(path) {
    return None;
  }
  let last = path.segments.last()?;
  let PathArguments::AngleBracketed(angle) = &last.arguments else {
    return None;
  };
  let mut type_args = angle.args.iter().filter_map(|arg| match arg {
    GenericArgument::Type(ty) => Some(ty),
    _ => None,
  });
  let _ok_ty = type_args.next()?;
  let err_ty = type_args.next()?;
  if type_args.next().is_some() {
    return None;
  }
  is_string_or_str_ref(err_ty).then_some(err_ty)
}

fn is_result_path(path: &Path) -> bool {
  let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
  matches!(names.as_slice(), [name] if name == "Result")
    || matches!(
      names.as_slice(),
      [root, module, name]
        if matches!(root.as_str(), "std" | "core") && module == "result" && name == "Result"
    )
}

fn is_string_or_str_ref(ty: &Type) -> bool {
  match unwrap_type_parens(ty) {
    Type::Path(type_path) if type_path.qself.is_none() => is_string_path(&type_path.path),
    Type::Reference(ty_ref) if ty_ref.mutability.is_none() => is_str_type(&ty_ref.elem),
    _ => false,
  }
}

fn is_string_path(path: &Path) -> bool {
  let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
  matches!(names.as_slice(), [name] if name == "String")
    || matches!(
      names.as_slice(),
      [root, module, name]
        if matches!(root.as_str(), "std" | "alloc") && module == "string" && name == "String"
    )
}

fn is_str_type(ty: &Type) -> bool {
  matches!(
    unwrap_type_parens(ty),
    Type::Path(type_path) if type_path.qself.is_none() && type_path.path.is_ident("str")
  )
}

fn unwrap_type_parens(mut ty: &Type) -> &Type {
  loop {
    match ty {
      Type::Paren(paren) => ty = &paren.elem,
      Type::Group(group) => ty = &group.elem,
      _ => return ty,
    }
  }
}

fn emit_string_error_diag(
  ctx: &SourceLineCtx<'_>,
  err_ty: &Type,
  context_label: &str,
  diags: &mut Vec<Diagnostic>,
) {
  let line = err_ty.span().start().line.max(1);
  let mut diag = Diagnostic::error(
    ctx.rel,
    line,
    "rust-no-string-error",
    format!(
      "String-typed {context_label} (`String` / `&str`) is forbidden in production Rust; define a structured error enum implementing `Display` and `Error`."
    ),
  );
  if let Some(sp) = valid_byte_span(ctx.source, err_ty.span().byte_range()) {
    diag = diag.with_span(sp);
  }
  diags.push(diag);
}

fn check_fields_for_debug_secrets(
  ctx: &SourceLineCtx<'_>,
  owner_label: &str,
  fields: &Fields,
  diags: &mut Vec<Diagnostic>,
) {
  let Fields::Named(named) = fields else {
    return;
  };
  for field in &named.named {
    if has_cfg_test_attrs(&field.attrs) {
      continue;
    }
    let Some(ident) = &field.ident else {
      continue;
    };
    let field_name = ident.to_string();
    if is_secret_field_name(&field_name) {
      let line = ident.span().start().line.max(1);
      let mut diag = Diagnostic::error(
        ctx.rel,
        line,
        "rust-redact-debug-secrets",
        format!(
          "Derived `Debug` on `{owner_label}` exposes secret-like field `{field_name}`; implement manual `fmt::Debug` redacting sensitive fields as `\"<redacted>\"`."
        ),
      );
      if let Some(sp) = valid_byte_span(ctx.source, ident.span().byte_range()) {
        diag = diag.with_span(sp);
      }
      diags.push(diag);
    }
  }
}

fn has_prod_debug_derive(attrs: &[Attribute]) -> bool {
  let mut found = false;
  for attr in attrs {
    if !matches!(attr.style, AttrStyle::Outer) {
      continue;
    }
    visit_prod_effective_meta(&attr.meta, &mut |meta| {
      if !found && meta_is_debug_derive(meta) {
        found = true;
      }
    });
  }
  found
}

fn visit_prod_effective_meta(meta: &Meta, f: &mut impl FnMut(&Meta)) {
  if meta.path().is_ident("cfg_attr") {
    if let Meta::List(list) = meta
      && let Ok(nested) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
      && let Some(predicate) = nested.first()
      && !cfg_meta_requires_test(predicate)
    {
      for inner in nested.iter().skip(1) {
        visit_prod_effective_meta(inner, f);
      }
    }
  } else {
    f(meta);
  }
}

fn meta_is_debug_derive(meta: &Meta) -> bool {
  let Meta::List(list) = meta else {
    return false;
  };
  if !list.path.is_ident("derive") {
    return false;
  }
  list
    .parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)
    .is_ok_and(|paths| paths.iter().any(is_debug_derive_path))
}

fn is_debug_derive_path(path: &Path) -> bool {
  let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
  matches!(names.as_slice(), [name] if name == "Debug")
    || matches!(names.as_slice(), [fmt, name] if fmt == "fmt" && name == "Debug")
    || matches!(
      names.as_slice(),
      [root, fmt, name]
        if matches!(root.as_str(), "std" | "core") && fmt == "fmt" && name == "Debug"
    )
}

fn is_secret_field_name(raw_ident: &str) -> bool {
  let normalized = raw_ident.strip_prefix("r#").unwrap_or(raw_ident).to_ascii_lowercase();
  let segments: Vec<&str> = normalized.split('_').filter(|seg| !seg.is_empty()).collect();
  if segments.iter().any(|seg| SECRET_SINGLE_SEGMENTS.contains(seg)) {
    return true;
  }
  segments.windows(2).any(|pair| {
    let (prefix, suffix) = (pair[0], pair[1]);
    (matches!(suffix, "key" | "keys") && SECRET_KEY_PREFIXES.contains(&prefix))
      || (matches!(suffix, "token" | "tokens") && SECRET_TOKEN_PREFIXES.contains(&prefix))
  })
}

fn is_non_unwinding_extern_abi(abi: Option<&Abi>) -> bool {
  let Some(abi) = abi else {
    return false;
  };
  abi.name.as_ref().is_none_or(|lit| {
    let name = lit.value();
    name != "Rust" && !name.ends_with("-unwind")
  })
}

fn is_panicking_macro_path(path: &Path) -> bool {
  let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
  let macro_name = match names.as_slice() {
    [name] => name.as_str(),
    [root, name] if matches!(root.as_str(), "std" | "core") => name.as_str(),
    _ => return false,
  };
  matches!(
    macro_name,
    "panic" | "assert" | "debug_assert" | "unreachable" | "todo" | "unimplemented"
  ) || macro_name.starts_with("assert_")
    || macro_name.starts_with("debug_assert_")
}

fn path_display(path: &Path) -> String {
  path.segments.iter().map(|seg| seg.ident.to_string()).collect::<Vec<_>>().join("::")
}

#[cfg(test)]
#[path = "safety_test.rs"]
mod tests;
