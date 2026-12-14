//! Test-block, hermetic-test, comment, tuple-return, and suppression hygiene gates.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
  ArrowFunctionExpression,
  Expression,
  Function,
  TSTupleElement,
  TSType,
  TSTypeAnnotation,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::scope::ScopeFlags;
use syn::spanned::Spanned;
use syn::visit::Visit as SynVisit;
use syn::{Attribute, Expr, Item, ItemFn, ItemMod};

use crate::config::{
  Diagnostic,
  LintError,
  RepoLintConfig,
  line_number_at_offset,
  normalize_rel_path,
  resolve_posix_join,
};
use crate::repo_io::read_utf8;

const MIN_BANNER_REPEAT: usize = 5;
const BANNER_CHARS: &[char] = &['=', '-', '*', '~', '_'];
const TS_COMMENT_SUPPRESSIONS: &[&str] =
  &["oxlint-disable", "eslint-disable", "@ts-ignore", "@ts-expect-error", "@ts-nocheck"];

type CrateMountMap = BTreeMap<String, BTreeMap<String, (String, usize)>>;

struct RustHygieneContext<'a> {
  cfg: &'a RepoLintConfig,
  crate_roots: &'a BTreeSet<String>,
}

pub(crate) fn check_hygiene(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
) -> Result<Vec<Diagnostic>, LintError> {
  let mut diags = Vec::new();
  let mut mounted_paths_by_crate = CrateMountMap::new();
  let crate_roots: BTreeSet<String> =
    files.iter().filter_map(|rel| rel.strip_suffix("/Cargo.toml")).map(str::to_owned).collect();
  let rust_ctx = RustHygieneContext { cfg, crate_roots: &crate_roots };

  for rel in files {
    if Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("rs")) {
      let content = read_utf8(&repo_root.join(rel))?;
      check_rust_hygiene(rel, &content, &rust_ctx, &mut mounted_paths_by_crate, &mut diags);
    } else if Path::new(rel).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ts")) {
      let content = read_utf8(&repo_root.join(rel))?;
      check_ts_hygiene(rel, &content, cfg, &mut diags);
    }
  }
  Ok(diags)
}

pub(crate) fn scan_rust_comments(source: &str) -> Vec<(usize, String)> {
  let bytes = source.as_bytes();
  let mut comments = Vec::new();
  let mut idx = 0;
  let mut line = 1;
  while idx < bytes.len() {
    if bytes[idx] == b'\n' {
      line += 1;
      idx += 1;
    } else if bytes[idx..].starts_with(b"//") {
      let start = idx;
      while idx < bytes.len() && bytes[idx] != b'\n' {
        idx += 1;
      }
      comments.push((line, source[start..idx].to_owned()));
    } else if bytes[idx..].starts_with(b"/*") {
      let start_line = line;
      let (end_idx, next_line) = consume_rust_block_comment(bytes, idx, line);
      comments.push((start_line, source[idx..end_idx].to_owned()));
      idx = end_idx;
      line = next_line;
    } else if let Some(end_raw) = try_consume_raw_string(bytes, idx) {
      line += source[idx..end_raw].matches('\n').count();
      idx = end_raw;
    } else if bytes[idx] == b'"' {
      let end_str = consume_double_quoted_string(bytes, idx + 1);
      line += source[idx..end_str].matches('\n').count();
      idx = end_str;
    } else {
      idx += 1;
    }
  }
  comments
}

pub(crate) fn is_test_like_path(rel: &str) -> bool {
  let wrapped = format!("/{rel}");
  rel.contains(".test.")
    || wrapped.contains("/tests/")
    || wrapped.ends_with("/conftest.py")
    || rel.ends_with("_test.rs")
    || rel.ends_with("_test.ts")
    || rel.ends_with("_test.py")
    || rel.contains("test_support.")
    || rel.contains("test.utils.")
}

#[must_use]
pub(crate) fn item_is_cfg_test(item: &Item) -> bool {
  match item {
    Item::Const(i) => has_cfg_test_attrs(&i.attrs),
    Item::Enum(i) => has_cfg_test_attrs(&i.attrs),
    Item::Fn(i) => has_cfg_test_attrs(&i.attrs),
    Item::Impl(i) => has_cfg_test_attrs(&i.attrs),
    Item::Mod(i) => has_cfg_test_attrs(&i.attrs),
    Item::Static(i) => has_cfg_test_attrs(&i.attrs),
    Item::Struct(i) => has_cfg_test_attrs(&i.attrs),
    Item::Trait(i) => has_cfg_test_attrs(&i.attrs),
    Item::Type(i) => has_cfg_test_attrs(&i.attrs),
    Item::Use(i) => has_cfg_test_attrs(&i.attrs),
    _ => false,
  }
}

#[must_use]
pub(crate) fn has_cfg_test_attrs(attrs: &[Attribute]) -> bool {
  attrs.iter().any(|attr| {
    attr.path().is_ident("cfg")
      && attr
        .meta
        .require_list()
        .is_ok_and(|list| list.tokens.to_string().replace(' ', "") == "test")
  })
}

#[must_use]
pub(crate) fn is_allowed_ts_boundary_suppression(raw_comment: &str) -> bool {
  let Some(body) = raw_comment.strip_prefix("//") else {
    return false;
  };
  if body.contains('\n') || body.contains('\r') {
    return false;
  }
  let Some(after_directive) = body.trim().strip_prefix("oxlint-disable-next-line") else {
    return false;
  };
  if !after_directive.starts_with([' ', '\t']) {
    return false;
  }
  let Some((rule_part, reason_part)) = after_directive.trim().split_once("--") else {
    return false;
  };
  rule_part.trim() == "typescript/no-unsafe-type-assertion" && !reason_part.trim().is_empty()
}

fn check_rust_hygiene(
  rel: &str,
  content: &str,
  ctx: &RustHygieneContext<'_>,
  mounted_paths_by_crate: &mut CrateMountMap,
  diags: &mut Vec<Diagnostic>,
) {
  for (line, text) in scan_rust_comments(content) {
    check_comment_text(rel, line, &text, diags);
  }
  let parsed = match syn::parse_file(content) {
    Ok(file) => file,
    Err(err) => {
      diags.push(Diagnostic::error(
        rel,
        err.span().start().line.max(1),
        "rust-syntax-error",
        format!("Rust syntax error: {err}"),
      ));
      return;
    }
  };
  let is_test_file = is_test_like_path(rel);
  let is_host_pkg =
    ctx.cfg.topology.host_packages.iter().any(|pkg| rel.starts_with(&format!("{pkg}/")));
  let crate_key = crate_root_prefix(rel, ctx.crate_roots);

  let mut visitor = RustHygieneVisitor {
    rel,
    is_test_file,
    in_test_scope: is_test_file,
    is_host_pkg,
    crate_key: &crate_key,
    mounted_paths_by_crate,
    diags,
  };
  visitor.visit_file(&parsed);
}

struct RustHygieneVisitor<'a> {
  rel: &'a str,
  is_test_file: bool,
  in_test_scope: bool,
  is_host_pkg: bool,
  crate_key: &'a str,
  mounted_paths_by_crate: &'a mut CrateMountMap,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'ast> SynVisit<'ast> for RustHygieneVisitor<'_> {
  fn visit_item_mod(&mut self, node: &'ast ItemMod) {
    let has_cfg_test = has_cfg_test_attrs(&node.attrs);
    let line = node.ident.span().start().line;
    if !self.is_test_file && has_cfg_test && node.content.is_some() {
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
    if let Some(path_val) = extract_path_attr(&node.attrs) {
      let parent_dir = Path::new(self.rel)
        .parent()
        .map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
      let resolved = resolve_posix_join(&parent_dir, &path_val);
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
    }
    let prev_scope = self.in_test_scope;
    self.in_test_scope = self.in_test_scope || has_cfg_test;
    syn::visit::visit_item_mod(self, node);
    self.in_test_scope = prev_scope;
  }

  fn visit_item_fn(&mut self, node: &'ast ItemFn) {
    let name = node.sig.ident.to_string();
    if has_test_attr(&node.attrs) && name.starts_with("test_") {
      self.diags.push(Diagnostic::error(
        self.rel,
        node.sig.ident.span().start().line,
        "rust-test-name-prefix",
        format!("Redundant `test_` prefix on `#[test] fn {name}`; use `<subject>_<behavior>`."),
      ));
    }
    let prev_scope = self.in_test_scope;
    self.in_test_scope = self.in_test_scope || has_cfg_test_attrs(&node.attrs);
    syn::visit::visit_item_fn(self, node);
    self.in_test_scope = prev_scope;
  }

  fn visit_path(&mut self, node: &'ast syn::Path) {
    if self.in_test_scope && !self.is_host_pkg && is_non_hermetic_rust_path(node) {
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
    if let Item::Use(item_use) = node
      && self.in_test_scope
      && !self.is_host_pkg
      && use_tree_has_non_hermetic(&item_use.tree)
    {
      self.diags.push(Diagnostic::error(
        self.rel,
        item_use.span().start().line,
        "rust-hermetic-test",
        "Non-hermetic `net` or `thread::sleep` import in library test outside `host_packages`.",
      ));
    }
    syn::visit::visit_item(self, node);
  }
}

fn check_ts_hygiene(rel: &str, content: &str, cfg: &RepoLintConfig, diags: &mut Vec<Diagnostic>) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel) else {
    return;
  };
  let parsed = Parser::new(&allocator, content, source_type).parse();
  if let Some(first_err) = parsed.diagnostics.first() {
    let err_line = first_err.labels.as_ref().first().map_or(1, |label| {
      line_number_at_offset(content, usize::try_from(label.offset()).unwrap_or(0))
    });
    diags.push(Diagnostic::error(
      rel,
      err_line,
      "ts-syntax-error",
      format!("TypeScript syntax error: {first_err}"),
    ));
    return;
  }
  let is_test = is_test_like_path(rel);
  let is_allowed_boundary = cfg.topology.allowed_suppression_paths.contains(rel);
  let allow_suppression = is_test || is_allowed_boundary;

  for comment in &parsed.program.comments {
    let start = usize::try_from(comment.span.start).unwrap_or(0);
    let end = usize::try_from(comment.span.end).unwrap_or(0).min(content.len());
    let text = &content[start.min(end)..end];
    let line = line_number_at_offset(content, start);
    check_comment_text(rel, line, text, diags);
    if TS_COMMENT_SUPPRESSIONS.iter().any(|tok| text.contains(tok))
      && !(is_allowed_boundary && comment.is_line() && is_allowed_ts_boundary_suppression(text))
    {
      diags.push(Diagnostic::error(
        rel,
        line,
        "no-suppression",
        "Naked TypeScript lint/compiler suppression comment is forbidden.",
      ));
    }
  }

  let mut visitor = TsHygieneVisitor { rel, source: content, is_test, allow_suppression, diags };
  visitor.visit_program(&parsed.program);
}

struct TsHygieneVisitor<'a> {
  rel: &'a str,
  source: &'a str,
  is_test: bool,
  allow_suppression: bool,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for TsHygieneVisitor<'_> {
  fn visit_ts_as_expression(&mut self, it: &oxc_ast::ast::TSAsExpression<'a>) {
    if !self.allow_suppression && is_double_unknown_cast(&it.expression) {
      let line = line_number_at_offset(self.source, usize::try_from(it.span.start).unwrap_or(0));
      self.diags.push(Diagnostic::error(
        self.rel,
        line,
        "no-suppression",
        "Production `as unknown as T` cast is forbidden outside `allowed_suppression_paths` and tests.",
      ));
    }
    walk::walk_ts_as_expression(self, it);
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    if !self.is_test {
      check_return_type_tuple(self.rel, self.source, it.return_type.as_deref(), self.diags);
    }
    walk::walk_function(self, it, flags);
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    if !self.is_test {
      check_return_type_tuple(self.rel, self.source, it.return_type.as_deref(), self.diags);
    }
    walk::walk_arrow_function_expression(self, it);
  }
}

fn check_return_type_tuple(
  rel: &str,
  source: &str,
  return_type: Option<&TSTypeAnnotation<'_>>,
  diags: &mut Vec<Diagnostic>,
) {
  if let Some(ret) = return_type
    && contains_homogeneous_tuple(&ret.type_annotation, source)
  {
    let line = line_number_at_offset(source, usize::try_from(ret.span.start).unwrap_or(0));
    diags.push(Diagnostic::error(
      rel,
      line,
      "ts-no-homogeneous-tuple",
      "Homogeneous positional tuple return type; return a named `readonly` object instead.",
    ));
  }
}

fn contains_homogeneous_tuple(ty: &TSType<'_>, source: &str) -> bool {
  match ty {
    TSType::TSTupleType(tuple) => {
      if tuple.element_types.len() < 2 {
        return false;
      }
      let mut tags = Vec::with_capacity(tuple.element_types.len());
      for elem in &tuple.element_types {
        if matches!(elem, TSTupleElement::TSNamedTupleMember(_)) {
          return false;
        }
        let span = elem.span();
        let s = usize::try_from(span.start).unwrap_or(0);
        let e = usize::try_from(span.end).unwrap_or(0).min(source.len());
        tags.push(source[s.min(e)..e].trim());
      }
      tags.windows(2).all(|pair| pair[0] == pair[1])
    }
    TSType::TSUnionType(union_ty) => {
      union_ty.types.iter().any(|member| contains_homogeneous_tuple(member, source))
    }
    TSType::TSTypeOperatorType(op) => contains_homogeneous_tuple(&op.type_annotation, source),
    TSType::TSParenthesizedType(paren) => {
      contains_homogeneous_tuple(&paren.type_annotation, source)
    }
    TSType::TSTypeReference(type_ref) => type_ref
      .type_arguments
      .as_ref()
      .is_some_and(|params| params.params.iter().any(|p| contains_homogeneous_tuple(p, source))),
    _ => false,
  }
}

fn is_double_unknown_cast(expr: &Expression<'_>) -> bool {
  match expr {
    Expression::ParenthesizedExpression(paren) => is_double_unknown_cast(&paren.expression),
    Expression::TSAsExpression(inner) => {
      matches!(inner.type_annotation, TSType::TSUnknownKeyword(_))
    }
    _ => false,
  }
}

fn check_comment_text(rel: &str, line: usize, comment: &str, diags: &mut Vec<Diagnostic>) {
  let stripped =
    comment.trim_start_matches("//").trim_start_matches("/*").trim_end_matches("*/").trim();
  if stripped.len() >= MIN_BANNER_REPEAT
    && BANNER_CHARS.iter().any(|&ch| {
      let pat: String = std::iter::repeat_n(ch, MIN_BANNER_REPEAT).collect();
      stripped.contains(&pat)
    })
  {
    diags.push(Diagnostic::error(
      rel,
      line,
      "comment-hygiene",
      "ASCII divider banner comment is forbidden.",
    ));
  }
  for marker in ["TODO", "FIXME"] {
    if let Some(idx) = stripped.find(marker) {
      let before_ok = idx == 0 || !stripped.as_bytes()[idx - 1].is_ascii_alphanumeric();
      let after_idx = idx + marker.len();
      let after_ok =
        after_idx == stripped.len() || matches!(stripped.as_bytes()[after_idx], b':' | b' ' | b'(');
      if before_ok && after_ok {
        diags.push(Diagnostic::error(
          rel,
          line,
          "comment-hygiene",
          format!("Untracked `{marker}` comment is forbidden; track items under `docs/plans/`."),
        ));
        break;
      }
    }
  }
}

fn consume_rust_block_comment(bytes: &[u8], start: usize, start_line: usize) -> (usize, usize) {
  let mut idx = start + 2;
  let mut depth = 1usize;
  let mut line = start_line;
  while idx < bytes.len() && depth > 0 {
    if bytes[idx] == b'\n' {
      line += 1;
      idx += 1;
    } else if bytes[idx..].starts_with(b"/*") {
      depth += 1;
      idx += 2;
    } else if bytes[idx..].starts_with(b"*/") {
      depth -= 1;
      idx += 2;
    } else {
      idx += 1;
    }
  }
  (idx, line)
}

fn try_consume_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
  let mut idx = start;
  if bytes.get(idx) == Some(&b'b') {
    idx += 1;
  }
  if bytes.get(idx) != Some(&b'r') {
    return None;
  }
  idx += 1;
  let mut hashes = 0usize;
  while bytes.get(idx) == Some(&b'#') {
    hashes += 1;
    idx += 1;
  }
  if bytes.get(idx) != Some(&b'"') {
    return None;
  }
  idx += 1;
  while idx < bytes.len() {
    if bytes[idx] == b'"'
      && idx + hashes < bytes.len()
      && bytes[idx + 1..=idx + hashes].iter().all(|&b| b == b'#')
    {
      return Some(idx + hashes + 1);
    }
    idx += 1;
  }
  Some(bytes.len())
}

fn consume_double_quoted_string(bytes: &[u8], mut idx: usize) -> usize {
  while idx < bytes.len() {
    if bytes[idx] == b'\\' {
      idx = (idx + 2).min(bytes.len());
    } else if bytes[idx] == b'"' {
      return idx + 1;
    } else {
      idx += 1;
    }
  }
  bytes.len()
}

fn has_test_attr(attrs: &[Attribute]) -> bool {
  attrs.iter().any(|attr| attr.path().segments.last().is_some_and(|seg| seg.ident == "test"))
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

#[cfg(test)]
#[path = "hygiene_test.rs"]
mod tests;
