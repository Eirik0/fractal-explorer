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

use super::attribute_order::valid_byte_span;
use crate::diagnostics::Diagnostic;
use crate::rules::test_attributes::{cfg_meta_requires_test, has_test_attribute};
use crate::rules::text_fix::SourceLineContext;
use crate::rules::{has_cfg_test_attributes, item_is_cfg_test};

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
  context: &SourceLineContext<'_>,
  parsed: &syn::File,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut visitor =
    RustSafetyVisitor { context, in_test_scope: false, in_extern_no_panic: false, diagnostics };
  visitor.visit_file(parsed);
}

struct RustSafetyVisitor<'a> {
  context: &'a SourceLineContext<'a>,
  in_test_scope: bool,
  in_extern_no_panic: bool,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl RustSafetyVisitor<'_> {
  fn visit_fn_like(
    &mut self,
    attributes: &[Attribute],
    signature: &Signature,
    has_body: bool,
    walk: impl FnOnce(&mut Self),
  ) {
    let previous_scope = self.in_test_scope;
    let previous_extern = self.in_extern_no_panic;
    let is_test = has_cfg_test_attributes(attributes) || has_test_attribute(attributes);
    self.in_test_scope = self.in_test_scope || is_test;
    if !self.in_test_scope {
      check_return_type_for_string_error(self.context, &signature.output, self.diagnostics);
    }
    self.in_extern_no_panic =
      !self.in_test_scope && has_body && is_non_unwinding_extern_abi(signature.abi.as_ref());
    walk(self);
    self.in_test_scope = previous_scope;
    self.in_extern_no_panic = previous_extern;
  }
}

impl<'ast> Visit<'ast> for RustSafetyVisitor<'_> {
  fn visit_item(&mut self, node: &'ast Item) {
    let previous_scope = self.in_test_scope;
    self.in_test_scope = self.in_test_scope || item_is_cfg_test(node);
    syn::visit::visit_item(self, node);
    self.in_test_scope = previous_scope;
  }

  fn visit_item_mod(&mut self, node: &'ast ItemMod) {
    let previous_scope = self.in_test_scope;
    let previous_extern = self.in_extern_no_panic;
    self.in_test_scope = self.in_test_scope || has_cfg_test_attributes(&node.attrs);
    self.in_extern_no_panic = false;
    syn::visit::visit_item_mod(self, node);
    self.in_test_scope = previous_scope;
    self.in_extern_no_panic = previous_extern;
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
      && !has_cfg_test_attributes(&node.attrs)
      && node.ident == "Error"
      && is_string_or_str_ref(&node.ty)
    {
      emit_string_error_diagnostic(
        self.context,
        &node.ty,
        "associated `type Error`",
        self.diagnostics,
      );
    }
    syn::visit::visit_impl_item_type(self, node);
  }

  fn visit_trait_item_type(&mut self, node: &'ast TraitItemType) {
    if !self.in_test_scope
      && !has_cfg_test_attributes(&node.attrs)
      && node.ident == "Error"
      && let Some((_, default_type)) = &node.default
      && is_string_or_str_ref(default_type)
    {
      emit_string_error_diagnostic(
        self.context,
        default_type,
        "associated `type Error`",
        self.diagnostics,
      );
    }
    syn::visit::visit_trait_item_type(self, node);
  }

  fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
    if !self.in_test_scope
      && !has_cfg_test_attributes(&node.attrs)
      && has_prod_debug_derive(&node.attrs)
    {
      check_fields_for_debug_secrets(
        self.context,
        &node.ident.to_string(),
        &node.fields,
        self.diagnostics,
      );
    }
    syn::visit::visit_item_struct(self, node);
  }

  fn visit_item_enum(&mut self, node: &'ast ItemEnum) {
    if !self.in_test_scope
      && !has_cfg_test_attributes(&node.attrs)
      && has_prod_debug_derive(&node.attrs)
    {
      let enum_name = node.ident.to_string();
      for variant in &node.variants {
        if !has_cfg_test_attributes(&variant.attrs) {
          let label = format!("{enum_name}::{}", variant.ident);
          check_fields_for_debug_secrets(self.context, &label, &variant.fields, self.diagnostics);
        }
      }
    }
    syn::visit::visit_item_enum(self, node);
  }

  fn visit_macro(&mut self, node: &'ast Macro) {
    if self.in_extern_no_panic && !self.in_test_scope && is_panicking_macro_path(&node.path) {
      let macro_name = path_display(&node.path);
      let line = node.path.span().start().line.max(1);
      let mut diagnostic = Diagnostic::error(
        self.context.path,
        line,
        "rust-extern-c-no-panic",
        format!(
          "Panicking macro `{macro_name}!` is forbidden inside non-unwinding `extern` function bodies."
        ),
      );
      if let Some(span) = valid_byte_span(self.context.source, node.path.span().byte_range()) {
        diagnostic = diagnostic.with_span(span);
      }
      self.diagnostics.push(diagnostic);
    }
    syn::visit::visit_macro(self, node);
  }

  fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
    if self.in_extern_no_panic && !self.in_test_scope {
      let method = node.method.to_string();
      if matches!(method.as_str(), "unwrap" | "expect" | "unwrap_err" | "expect_err") {
        let line = node.method.span().start().line.max(1);
        let mut diagnostic = Diagnostic::error(
          self.context.path,
          line,
          "rust-extern-c-no-panic",
          format!(
            "Panicking call `.{method}()` is forbidden inside non-unwinding `extern` function bodies."
          ),
        );
        if let Some(span) = valid_byte_span(self.context.source, node.method.span().byte_range()) {
          diagnostic = diagnostic.with_span(span);
        }
        self.diagnostics.push(diagnostic);
      }
    }
    syn::visit::visit_expr_method_call(self, node);
  }
}

struct ReturnTypeStringErrorVisitor<'a> {
  context: &'a SourceLineContext<'a>,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for ReturnTypeStringErrorVisitor<'_> {
  fn visit_type_path(&mut self, node: &'ast TypePath) {
    if node.qself.is_none()
      && let Some(error_type) = extract_string_error_from_result_path(&node.path)
    {
      emit_string_error_diagnostic(
        self.context,
        error_type,
        "`Result` error type",
        self.diagnostics,
      );
    }
    syn::visit::visit_type_path(self, node);
  }
}

fn check_return_type_for_string_error(
  context: &SourceLineContext<'_>,
  output: &ReturnType,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if let ReturnType::Type(_, return_type) = output {
    let mut visitor = ReturnTypeStringErrorVisitor { context, diagnostics };
    visitor.visit_type(return_type);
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
    GenericArgument::Type(arg_type) => Some(arg_type),
    _ => None,
  });
  let _ok_type = type_args.next()?;
  let error_type = type_args.next()?;
  if type_args.next().is_some() {
    return None;
  }
  is_string_or_str_ref(error_type).then_some(error_type)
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

fn is_string_or_str_ref(rust_type: &Type) -> bool {
  match unwrap_type_parens(rust_type) {
    Type::Path(type_path) if type_path.qself.is_none() => is_string_path(&type_path.path),
    Type::Reference(type_ref) if type_ref.mutability.is_none() => is_str_type(&type_ref.elem),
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

fn is_str_type(rust_type: &Type) -> bool {
  matches!(
    unwrap_type_parens(rust_type),
    Type::Path(type_path) if type_path.qself.is_none() && type_path.path.is_ident("str")
  )
}

fn unwrap_type_parens(mut rust_type: &Type) -> &Type {
  loop {
    match rust_type {
      Type::Paren(paren) => rust_type = &paren.elem,
      Type::Group(group) => rust_type = &group.elem,
      _ => return rust_type,
    }
  }
}

fn emit_string_error_diagnostic(
  context: &SourceLineContext<'_>,
  error_type: &Type,
  context_label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let line = error_type.span().start().line.max(1);
  let mut diagnostic = Diagnostic::error(
    context.path,
    line,
    "rust-no-string-error",
    format!(
      "String-typed {context_label} (`String` / `&str`) is forbidden in production Rust; define a structured error enum implementing `Display` and `Error`."
    ),
  );
  if let Some(span) = valid_byte_span(context.source, error_type.span().byte_range()) {
    diagnostic = diagnostic.with_span(span);
  }
  diagnostics.push(diagnostic);
}

fn check_fields_for_debug_secrets(
  context: &SourceLineContext<'_>,
  owner_label: &str,
  fields: &Fields,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Fields::Named(named) = fields else {
    return;
  };
  for field in &named.named {
    if has_cfg_test_attributes(&field.attrs) {
      continue;
    }
    let Some(identifier) = &field.ident else {
      continue;
    };
    let field_name = identifier.to_string();
    if is_secret_field_name(&field_name) {
      let line = identifier.span().start().line.max(1);
      let mut diagnostic = Diagnostic::error(
        context.path,
        line,
        "rust-redact-debug-secrets",
        format!(
          "Derived `Debug` on `{owner_label}` exposes secret-like field `{field_name}`; implement manual `fmt::Debug` redacting sensitive fields as `\"<redacted>\"`."
        ),
      );
      if let Some(span) = valid_byte_span(context.source, identifier.span().byte_range()) {
        diagnostic = diagnostic.with_span(span);
      }
      diagnostics.push(diagnostic);
    }
  }
}

fn has_prod_debug_derive(attributes: &[Attribute]) -> bool {
  let mut found = false;
  for attribute in attributes {
    if !matches!(attribute.style, AttrStyle::Outer) {
      continue;
    }
    visit_prod_effective_meta(&attribute.meta, &mut |meta| {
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

fn is_secret_field_name(raw_identifier: &str) -> bool {
  let normalized = raw_identifier.strip_prefix("r#").unwrap_or(raw_identifier).to_ascii_lowercase();
  let segments: Vec<&str> = normalized.split('_').filter(|segment| !segment.is_empty()).collect();
  if segments.iter().any(|segment| SECRET_SINGLE_SEGMENTS.contains(segment)) {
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
  abi.name.as_ref().is_none_or(|literal| {
    let name = literal.value();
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
  path.segments.iter().map(|segment| segment.ident.to_string()).collect::<Vec<_>>().join("::")
}

#[cfg(test)]
#[path = "safety_test.rs"]
mod tests;
