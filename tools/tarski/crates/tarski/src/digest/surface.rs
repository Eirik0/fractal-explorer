//! Rust and TypeScript AST public-signature, import, and governance surface extractors.

use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{Declaration, ModuleDeclaration};
use oxc_parser::Parser as OxcParser;
use oxc_span::{GetSpan, SourceType};
use quote::ToTokens;
use syn::visit::Visit;
use syn::{Attribute, FnArg, ImplItem, Item, ReturnType, Signature, Type, Visibility};

const MAX_SIGNATURE_LEN: usize = 110;
const MAX_SIGNATURE_RETURN_LEN: usize = 40;

#[derive(Default)]
pub(super) struct RustSurface {
  pub(super) signatures: BTreeSet<String>,
  pub(super) imports: BTreeSet<String>,
  pub(super) governance: BTreeMap<String, i64>,
}

#[derive(Default)]
pub(super) struct TsSurface {
  pub(super) signatures: BTreeSet<String>,
  pub(super) imports: BTreeSet<String>,
  pub(super) governance: BTreeMap<String, i64>,
}

pub(super) fn analyze_rust_surface(
  source: &str,
  include_signatures: bool,
  workspace_crates: &BTreeSet<String>,
) -> RustSurface {
  if source.trim().is_empty() {
    return RustSurface::default();
  }
  let Ok(parsed) = syn::parse_file(source) else {
    return RustSurface::default();
  };

  let mut signatures = BTreeSet::new();
  let mut imports = BTreeSet::new();
  for item in &parsed.items {
    if let Item::Use(item_use) = item {
      let rendered = collapse_whitespace(&item_use.to_token_stream().to_string());
      let trimmed = rendered.trim_end_matches(';').trim();
      if is_relevant_rust_import(trimmed, workspace_crates) {
        imports.insert(truncate_chars(trimmed, 100));
      }
    }
    if include_signatures {
      collect_rust_item_signatures(item, &mut signatures);
    }
  }

  let mut attribute_counter = RustGovernanceCounter::default();
  attribute_counter.visit_file(&parsed);
  let mut governance = BTreeMap::new();
  governance.insert("rust_expect".to_owned(), attribute_counter.expects);
  governance.insert("rust_must_use".to_owned(), attribute_counter.must_uses);
  governance.insert("rust_inline".to_owned(), attribute_counter.inlines);
  RustSurface { signatures, imports, governance }
}

pub(super) fn analyze_ts_surface(path: &str, source: &str, include_signatures: bool) -> TsSurface {
  if source.trim().is_empty() {
    return TsSurface::default();
  }
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path) else {
    return TsSurface::default();
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  let mut signatures = BTreeSet::new();
  let mut imports = BTreeSet::new();

  for statement in &parsed.program.body {
    if let Some(module_declaration) = statement.as_module_declaration() {
      match module_declaration {
        ModuleDeclaration::ImportDeclaration(import_declaration) => {
          let slice =
            slice_span(source, import_declaration.span.start, import_declaration.span.end);
          let compact = collapse_whitespace(slice.trim_end_matches(';'));
          imports.insert(truncate_chars(&compact, 100));
        }
        ModuleDeclaration::ExportDeclaration(exp) if include_signatures => {
          if let Some(signature) =
            format_ts_export_declaration(source, exp.span.start, &exp.declaration)
          {
            signatures.insert(signature);
          }
        }
        _ => {}
      }
    }
  }

  let boundary_suppressions = parsed
    .program
    .comments
    .iter()
    .filter(|comment| {
      comment.is_line()
        && tarski_core::lang::is_allowed_ts_boundary_suppression(slice_span(
          source,
          comment.span.start,
          comment.span.end,
        ))
    })
    .count();
  let mut governance = BTreeMap::new();
  governance.insert(
    "ts_boundary_suppressions".to_owned(),
    i64::try_from(boundary_suppressions).unwrap_or(0),
  );
  TsSurface { signatures, imports, governance }
}

pub(super) fn slice_span(source: &str, start: u32, end: u32) -> &str {
  let s = usize::try_from(start).unwrap_or(0).min(source.len());
  let e = usize::try_from(end).unwrap_or(0).min(source.len());
  &source[s.min(e)..e]
}

pub(super) fn elide_signature_middle(compact: &str) -> String {
  if compact.chars().count() <= MAX_SIGNATURE_LEN {
    return compact.to_owned();
  }
  for (separator, close_prefix) in [(" -> ", "...) -> "), ("): ", "...): ")] {
    if let Some((head, return_tail)) = compact.rsplit_once(separator)
      && compact.contains('(')
    {
      let return_truncated = truncate_chars(return_tail, MAX_SIGNATURE_RETURN_LEN);
      let tail = format!("{close_prefix}{return_truncated}");
      let keep = MAX_SIGNATURE_LEN.saturating_sub(tail.chars().count()).max(1);
      return format!("{}{tail}", truncate_chars(head, keep));
    }
  }
  format!("{}...", truncate_chars(compact, MAX_SIGNATURE_LEN - 3))
}

pub(super) fn truncate_chars(s: &str, max_chars: usize) -> String {
  s.chars().take(max_chars).collect()
}

fn is_relevant_rust_import(statement: &str, workspace_crates: &BTreeSet<String>) -> bool {
  let body = statement
    .strip_prefix("pub(crate) ")
    .or_else(|| statement.strip_prefix("pub(super) "))
    .or_else(|| statement.strip_prefix("pub "))
    .unwrap_or(statement);
  let Some(after_use) = body.strip_prefix("use ") else {
    return false;
  };
  let root_identifier = after_use.split([':', ';', ' ', '{']).next().unwrap_or_default();
  matches!(root_identifier, "crate" | "super" | "self")
    || workspace_crates.contains(root_identifier)
}

fn collect_rust_item_signatures(item: &Item, out: &mut BTreeSet<String>) {
  match item {
    Item::Fn(f) if is_non_private(&f.vis) => {
      out.insert(format_rust_fn_signature(&f.vis, &f.sig, ""));
    }
    Item::Struct(s) if is_non_private(&s.vis) => {
      let visibility = render_visibility(&s.vis);
      let generics_str = collapse_whitespace(&s.generics.to_token_stream().to_string());
      let has_lt = s.generics.lifetimes().next().is_some();
      out.insert(finalize_signature(
        &format!("{visibility} struct {}{generics_str}", s.ident),
        false,
        has_lt,
        false,
      ));
    }
    Item::Enum(e) if is_non_private(&e.vis) => {
      let visibility = render_visibility(&e.vis);
      out.insert(finalize_signature(
        &format!("{visibility} enum {}", e.ident),
        false,
        false,
        false,
      ));
    }
    Item::Trait(t) if is_non_private(&t.vis) => {
      let visibility = render_visibility(&t.vis);
      out.insert(finalize_signature(
        &format!("{visibility} trait {}", t.ident),
        false,
        false,
        false,
      ));
    }
    Item::Type(t) if is_non_private(&t.vis) => {
      let visibility = render_visibility(&t.vis);
      out.insert(finalize_signature(
        &format!("{visibility} type {}", t.ident),
        false,
        false,
        false,
      ));
    }
    Item::Mod(m) if is_non_private(&m.vis) => {
      let visibility = render_visibility(&m.vis);
      out.insert(format!("{visibility} mod {}", m.ident));
    }
    Item::Use(u) if is_non_private(&u.vis) => {
      let raw = collapse_whitespace(&u.to_token_stream().to_string());
      out.insert(elide_signature_middle(raw.trim_end_matches(';')));
    }
    Item::Impl(item_impl) if item_impl.trait_.is_none() => {
      let owner = collapse_whitespace(&item_impl.self_ty.to_token_stream().to_string());
      for impl_item in &item_impl.items {
        if let ImplItem::Fn(m) = impl_item
          && is_non_private(&m.vis)
        {
          out.insert(format_rust_fn_signature(&m.vis, &m.sig, &format!("{owner}::")));
        }
      }
    }
    _ => {}
  }
}

fn format_rust_fn_signature(
  visibility: &Visibility,
  signature: &Signature,
  owner_prefix: &str,
) -> String {
  let visibility_text = render_visibility(visibility);
  let const_s = if signature.constness.is_some() { "const " } else { "" };
  let async_s = if signature.asyncness.is_some() { "async " } else { "" };
  let unsafe_s = if matches!(signature.safety, syn::Safety::Unsafe(_)) { "unsafe " } else { "" };
  let inputs = collapse_whitespace(&signature.inputs.to_token_stream().to_string());
  let return_type = match &signature.output {
    ReturnType::Default => String::new(),
    ReturnType::Type(_, output_type) => {
      format!(" -> {}", collapse_whitespace(&output_type.to_token_stream().to_string()))
    }
  };

  let has_mut_self = signature.inputs.iter().any(|arg| {
    matches!(
      arg,
      FnArg::Receiver(r) if matches!(r.kind, syn::ReceiverKind::Reference(_, _, Some(_)))
    )
  });
  let mut inspector = SignatureTagVisitor::default();
  inspector.visit_signature(signature);

  let raw = format!(
    "{visibility_text} {const_s}{async_s}{unsafe_s}fn {owner_prefix}{}({inputs}){return_type}",
    signature.ident
  );
  finalize_signature(&raw, has_mut_self, inspector.has_lifetime, inspector.has_callback)
}

#[derive(Default)]
struct SignatureTagVisitor {
  has_lifetime: bool,
  has_callback: bool,
}

impl<'ast> Visit<'ast> for SignatureTagVisitor {
  fn visit_lifetime(&mut self, lt: &'ast syn::Lifetime) {
    if lt.ident != "_" && lt.ident != "static" {
      self.has_lifetime = true;
    }
    syn::visit::visit_lifetime(self, lt);
  }

  fn visit_path(&mut self, path: &'ast syn::Path) {
    if let Some(last) = path.segments.last()
      && matches!(last.ident.to_string().as_str(), "Fn" | "FnMut" | "FnOnce")
    {
      self.has_callback = true;
    }
    syn::visit::visit_path(self, path);
  }

  fn visit_type(&mut self, rust_type: &'ast Type) {
    if matches!(rust_type, Type::FnPtr(_)) {
      self.has_callback = true;
    }
    syn::visit::visit_type(self, rust_type);
  }
}

#[derive(Default)]
struct RustGovernanceCounter {
  expects: i64,
  must_uses: i64,
  inlines: i64,
}

impl<'ast> Visit<'ast> for RustGovernanceCounter {
  fn visit_attribute(&mut self, attribute: &'ast Attribute) {
    if attribute.path().is_ident("expect") {
      self.expects += 1;
    } else if attribute.path().is_ident("must_use") {
      self.must_uses += 1;
    } else if attribute.path().is_ident("inline") {
      self.inlines += 1;
    }
    syn::visit::visit_attribute(self, attribute);
  }
}

fn format_ts_export_declaration(
  source: &str,
  exp_start: u32,
  declaration: &Declaration<'_>,
) -> Option<String> {
  let end = match declaration {
    Declaration::FunctionDeclaration(f) => f.body.as_ref().map_or(f.span.end, |b| b.span.start),
    Declaration::ClassDeclaration(c) => c.body.span.start,
    Declaration::TSInterfaceDeclaration(i) => i.body.span.start,
    Declaration::TSTypeAliasDeclaration(t) => t.type_annotation.span().start,
    Declaration::VariableDeclaration(v) => v
      .declarations
      .first()
      .and_then(|d| d.init.as_ref().map(|init| init.span().start))
      .unwrap_or(v.span.end),
    _ => return None,
  };
  let raw = slice_span(source, exp_start, end);
  let trimmed = raw.trim().trim_end_matches(['{', '=', ';']).trim();
  (!trimmed.is_empty()).then(|| elide_signature_middle(&collapse_whitespace(trimmed)))
}

fn is_non_private(visibility: &Visibility) -> bool {
  match visibility {
    Visibility::Public(_) => true,
    Visibility::Restricted(r) => !(r.path.is_ident("self") && r.in_token.is_none()),
    Visibility::Inherited => false,
  }
}

fn render_visibility(visibility: &Visibility) -> String {
  collapse_whitespace(&visibility.to_token_stream().to_string())
}

fn finalize_signature(
  raw: &str,
  has_mut_self: bool,
  has_lifetime: bool,
  has_callback: bool,
) -> String {
  let mut tags = Vec::new();
  if has_mut_self {
    tags.push("&mut self");
  }
  if has_lifetime {
    tags.push("lifetime");
  }
  if has_callback {
    tags.push("callback");
  }
  let compact = elide_signature_middle(&collapse_whitespace(raw));
  if tags.is_empty() { compact } else { format!("{compact} [{}]", tags.join(" | ")) }
}

fn collapse_whitespace(raw: &str) -> String {
  raw
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
    .replace(" :: ", "::")
    .replace("( ", "(")
    .replace(" )", ")")
    .replace(" ,", ",")
    .replace("& mut ", "&mut ")
    .replace("& '", "&'")
    .replace("< '", "<'")
}
