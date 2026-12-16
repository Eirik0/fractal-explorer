//! Rust and TypeScript AST public-signature, import, and governance surface extractors.

use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{Declaration, ModuleDeclaration};
use oxc_parser::Parser as OxcParser;
use oxc_span::{GetSpan, SourceType};
use quote::ToTokens;
use syn::visit::Visit;
use syn::{Attribute, FnArg, ImplItem, Item, ReturnType, Signature, Type, Visibility};

const MAX_SIG_LEN: usize = 110;
const MAX_SIG_RETURN_LEN: usize = 40;

#[derive(Default)]
pub(super) struct RustSurface {
  pub(super) sigs: BTreeSet<String>,
  pub(super) imports: BTreeSet<String>,
  pub(super) gov: BTreeMap<String, i64>,
}

#[derive(Default)]
pub(super) struct TsSurface {
  pub(super) sigs: BTreeSet<String>,
  pub(super) imports: BTreeSet<String>,
  pub(super) gov: BTreeMap<String, i64>,
}

pub(super) fn analyze_rust_surface(
  source: &str,
  include_sigs: bool,
  workspace_crates: &BTreeSet<String>,
) -> RustSurface {
  if source.trim().is_empty() {
    return RustSurface::default();
  }
  let Ok(parsed) = syn::parse_file(source) else {
    return RustSurface::default();
  };

  let mut sigs = BTreeSet::new();
  let mut imports = BTreeSet::new();
  for item in &parsed.items {
    if let Item::Use(item_use) = item {
      let rendered = collapse_ws(&item_use.to_token_stream().to_string());
      let trimmed = rendered.trim_end_matches(';').trim();
      if is_relevant_rust_import(trimmed, workspace_crates) {
        imports.insert(truncate_chars(trimmed, 100));
      }
    }
    if include_sigs {
      collect_rust_item_sigs(item, &mut sigs);
    }
  }

  let mut attr_counter = RustGovCounter::default();
  attr_counter.visit_file(&parsed);
  let mut gov = BTreeMap::new();
  gov.insert("rust_expect".to_owned(), attr_counter.expects);
  gov.insert("rust_must_use".to_owned(), attr_counter.must_uses);
  gov.insert("rust_inline".to_owned(), attr_counter.inlines);
  RustSurface { sigs, imports, gov }
}

pub(super) fn analyze_ts_surface(rel: &str, source: &str, include_sigs: bool) -> TsSurface {
  if source.trim().is_empty() {
    return TsSurface::default();
  }
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel) else {
    return TsSurface::default();
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  let mut sigs = BTreeSet::new();
  let mut imports = BTreeSet::new();

  for stmt in &parsed.program.body {
    if let Some(mod_decl) = stmt.as_module_declaration() {
      match mod_decl {
        ModuleDeclaration::ImportDeclaration(imp) => {
          let slice = slice_span(source, imp.span.start, imp.span.end);
          let compact = collapse_ws(slice.trim_end_matches(';'));
          imports.insert(truncate_chars(&compact, 100));
        }
        ModuleDeclaration::ExportDeclaration(exp) if include_sigs => {
          if let Some(sig) = format_ts_export_decl(source, exp.span.start, &exp.declaration) {
            sigs.insert(sig);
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
        && repo_lint_core::lang::is_allowed_ts_boundary_suppression(slice_span(
          source,
          comment.span.start,
          comment.span.end,
        ))
    })
    .count();
  let mut gov = BTreeMap::new();
  gov.insert(
    "ts_boundary_suppressions".to_owned(),
    i64::try_from(boundary_suppressions).unwrap_or(0),
  );
  TsSurface { sigs, imports, gov }
}

pub(super) fn slice_span(source: &str, start: u32, end: u32) -> &str {
  let s = usize::try_from(start).unwrap_or(0).min(source.len());
  let e = usize::try_from(end).unwrap_or(0).min(source.len());
  &source[s.min(e)..e]
}

pub(super) fn elide_sig_middle(compact: &str) -> String {
  if compact.chars().count() <= MAX_SIG_LEN {
    return compact.to_owned();
  }
  for (sep, close_prefix) in [(" -> ", "...) -> "), ("): ", "...): ")] {
    if let Some((head, ret_tail)) = compact.rsplit_once(sep)
      && compact.contains('(')
    {
      let ret_truncated = truncate_chars(ret_tail, MAX_SIG_RETURN_LEN);
      let tail = format!("{close_prefix}{ret_truncated}");
      let keep = MAX_SIG_LEN.saturating_sub(tail.chars().count()).max(1);
      return format!("{}{tail}", truncate_chars(head, keep));
    }
  }
  format!("{}...", truncate_chars(compact, MAX_SIG_LEN - 3))
}

pub(super) fn truncate_chars(s: &str, max_chars: usize) -> String {
  s.chars().take(max_chars).collect()
}

fn is_relevant_rust_import(stmt: &str, workspace_crates: &BTreeSet<String>) -> bool {
  let body = stmt
    .strip_prefix("pub(crate) ")
    .or_else(|| stmt.strip_prefix("pub(super) "))
    .or_else(|| stmt.strip_prefix("pub "))
    .unwrap_or(stmt);
  let Some(after_use) = body.strip_prefix("use ") else {
    return false;
  };
  let root_ident = after_use.split([':', ';', ' ', '{']).next().unwrap_or_default();
  matches!(root_ident, "crate" | "super" | "self") || workspace_crates.contains(root_ident)
}

fn collect_rust_item_sigs(item: &Item, out: &mut BTreeSet<String>) {
  match item {
    Item::Fn(f) if is_non_private(&f.vis) => {
      out.insert(format_rust_fn_sig(&f.vis, &f.sig, ""));
    }
    Item::Struct(s) if is_non_private(&s.vis) => {
      let vis = render_vis(&s.vis);
      let generics_str = collapse_ws(&s.generics.to_token_stream().to_string());
      let has_lt = s.generics.lifetimes().next().is_some();
      out.insert(finalize_sig(
        &format!("{vis} struct {}{generics_str}", s.ident),
        false,
        has_lt,
        false,
      ));
    }
    Item::Enum(e) if is_non_private(&e.vis) => {
      let vis = render_vis(&e.vis);
      out.insert(finalize_sig(&format!("{vis} enum {}", e.ident), false, false, false));
    }
    Item::Trait(t) if is_non_private(&t.vis) => {
      let vis = render_vis(&t.vis);
      out.insert(finalize_sig(&format!("{vis} trait {}", t.ident), false, false, false));
    }
    Item::Type(t) if is_non_private(&t.vis) => {
      let vis = render_vis(&t.vis);
      out.insert(finalize_sig(&format!("{vis} type {}", t.ident), false, false, false));
    }
    Item::Mod(m) if is_non_private(&m.vis) => {
      let vis = render_vis(&m.vis);
      out.insert(format!("{vis} mod {}", m.ident));
    }
    Item::Use(u) if is_non_private(&u.vis) => {
      let raw = collapse_ws(&u.to_token_stream().to_string());
      out.insert(elide_sig_middle(raw.trim_end_matches(';')));
    }
    Item::Impl(imp) if imp.trait_.is_none() => {
      let owner = collapse_ws(&imp.self_ty.to_token_stream().to_string());
      for ii in &imp.items {
        if let ImplItem::Fn(m) = ii
          && is_non_private(&m.vis)
        {
          out.insert(format_rust_fn_sig(&m.vis, &m.sig, &format!("{owner}::")));
        }
      }
    }
    _ => {}
  }
}

fn format_rust_fn_sig(vis: &Visibility, sig: &Signature, owner_prefix: &str) -> String {
  let vis_s = render_vis(vis);
  let const_s = if sig.constness.is_some() { "const " } else { "" };
  let async_s = if sig.asyncness.is_some() { "async " } else { "" };
  let unsafe_s = if matches!(sig.safety, syn::Safety::Unsafe(_)) { "unsafe " } else { "" };
  let inputs = collapse_ws(&sig.inputs.to_token_stream().to_string());
  let ret = match &sig.output {
    ReturnType::Default => String::new(),
    ReturnType::Type(_, ty) => format!(" -> {}", collapse_ws(&ty.to_token_stream().to_string())),
  };

  let has_mut_self = sig.inputs.iter().any(|arg| {
    matches!(
      arg,
      FnArg::Receiver(r) if matches!(r.kind, syn::ReceiverKind::Reference(_, _, Some(_)))
    )
  });
  let mut inspector = SigTagVisitor::default();
  inspector.visit_signature(sig);

  let raw =
    format!("{vis_s} {const_s}{async_s}{unsafe_s}fn {owner_prefix}{}({inputs}){ret}", sig.ident);
  finalize_sig(&raw, has_mut_self, inspector.has_lifetime, inspector.has_callback)
}

#[derive(Default)]
struct SigTagVisitor {
  has_lifetime: bool,
  has_callback: bool,
}

impl<'ast> Visit<'ast> for SigTagVisitor {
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

  fn visit_type(&mut self, ty: &'ast Type) {
    if matches!(ty, Type::FnPtr(_)) {
      self.has_callback = true;
    }
    syn::visit::visit_type(self, ty);
  }
}

#[derive(Default)]
struct RustGovCounter {
  expects: i64,
  must_uses: i64,
  inlines: i64,
}

impl<'ast> Visit<'ast> for RustGovCounter {
  fn visit_attribute(&mut self, attr: &'ast Attribute) {
    if attr.path().is_ident("expect") {
      self.expects += 1;
    } else if attr.path().is_ident("must_use") {
      self.must_uses += 1;
    } else if attr.path().is_ident("inline") {
      self.inlines += 1;
    }
    syn::visit::visit_attribute(self, attr);
  }
}

fn format_ts_export_decl(source: &str, exp_start: u32, decl: &Declaration<'_>) -> Option<String> {
  let end = match decl {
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
  (!trimmed.is_empty()).then(|| elide_sig_middle(&collapse_ws(trimmed)))
}

fn is_non_private(vis: &Visibility) -> bool {
  match vis {
    Visibility::Public(_) => true,
    Visibility::Restricted(r) => !(r.path.is_ident("self") && r.in_token.is_none()),
    Visibility::Inherited => false,
  }
}

fn render_vis(vis: &Visibility) -> String {
  collapse_ws(&vis.to_token_stream().to_string())
}

fn finalize_sig(raw: &str, has_mut_self: bool, has_lifetime: bool, has_callback: bool) -> String {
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
  let compact = elide_sig_middle(&collapse_ws(raw));
  if tags.is_empty() { compact } else { format!("{compact} [{}]", tags.join(" | ")) }
}

fn collapse_ws(raw: &str) -> String {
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
