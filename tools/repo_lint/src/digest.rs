//! Unified `S0` AST surface, import, constant, governance, and Markdown digest extractor.

use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{
  Declaration,
  Expression,
  ModuleDeclaration,
  UnaryOperator,
  VariableDeclarationKind,
};
use oxc_parser::Parser as OxcParser;
use oxc_span::{GetSpan, SourceType};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser as MdParser, Tag, TagEnd};
use quote::ToTokens;
use serde::{Deserialize, Serialize};
use syn::visit::Visit;
use syn::{
  Attribute,
  Expr,
  FnArg,
  ImplItem,
  Item,
  Lit,
  ReturnType,
  Signature,
  Type,
  UnOp,
  Visibility,
};

use crate::config::{LintError, has_ext, normalize_rel_path, strip_jsonc_comments};

const MAX_CONST_VALUE_LEN: usize = 72;
const MAX_SIG_LEN: usize = 110;
const MAX_SIG_RETURN_LEN: usize = 40;
const MIN_CONST_NAME_LEN: usize = 3;
const MAX_ROADMAP_PHASE_LINES: usize = 18;
const MIN_ROADMAP_PHASES: usize = 2;

#[derive(Debug, Default, Deserialize)]
struct DigestRequest {
  #[serde(default)]
  file_pairs: Vec<FilePairInput>,
  #[serde(default)]
  constant_files: Vec<ConstantFileInput>,
  #[serde(default)]
  roadmap_files: Vec<RoadmapFileInput>,
  #[serde(default)]
  workspace_crates: BTreeSet<String>,
}

#[derive(Debug, Deserialize)]
struct FilePairInput {
  path: String,
  role: String,
  #[serde(default)]
  base_text: String,
  #[serde(default)]
  target_text: String,
}

#[derive(Debug, Deserialize)]
struct ConstantFileInput {
  path: String,
  text: String,
}

#[derive(Debug, Deserialize)]
struct RoadmapFileInput {
  heading_level: u8,
  heading_prefix: String,
  text: String,
}

#[derive(Debug, Default, Serialize)]
struct DigestResponse {
  signature_deltas: Vec<String>,
  added_signatures: Vec<String>,
  added_imports: Vec<String>,
  governance_delta: BTreeMap<String, i64>,
  constants: Vec<ExtractedConstant>,
  roadmap_horizon: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
struct ExtractedConstant {
  path: String,
  name: String,
  rendered: String,
}

pub(crate) fn run_digest_json(
  request_json: &str,
  repo_workspace_crates: &BTreeSet<String>,
) -> Result<String, LintError> {
  let mut req: DigestRequest = serde_json::from_str(request_json).map_err(|err| {
    LintError::Parse { path: "digest-request.json".to_owned(), message: err.to_string() }
  })?;
  req.workspace_crates = req
    .workspace_crates
    .into_iter()
    .map(|name| name.replace('-', "_"))
    .chain(repo_workspace_crates.iter().map(|name| name.replace('-', "_")))
    .collect();
  let resp = evaluate_digest(&req);
  serde_json::to_string(&resp).map_err(|err| LintError::Parse {
    path: "digest-response.json".to_owned(),
    message: err.to_string(),
  })
}

fn evaluate_digest(req: &DigestRequest) -> DigestResponse {
  let mut acc = DigestAccumulator::default();

  for pair in &req.file_pairs {
    let norm = normalize_rel_path(&pair.path);
    process_file_pair(&norm, pair, &req.workspace_crates, &mut acc);
  }

  acc.gov_totals.retain(|_, delta| *delta != 0);
  let mut constants = Vec::new();
  for cf in &req.constant_files {
    let norm = normalize_rel_path(&cf.path);
    if has_ext(&norm, "rs") {
      constants.extend(extract_rust_constants(&norm, &cf.text));
    } else if has_ext(&norm, "ts") {
      constants.extend(extract_ts_constants(&norm, &cf.text));
    }
  }

  let mut roadmap_blocks = Vec::new();
  for rf in &req.roadmap_files {
    roadmap_blocks.extend(extract_active_roadmap_sections(
      &rf.text,
      rf.heading_level,
      &rf.heading_prefix,
    ));
  }

  DigestResponse {
    signature_deltas: acc.sig_deltas,
    added_signatures: acc.added_sigs,
    added_imports: acc.added_imports,
    governance_delta: acc.gov_totals,
    constants,
    roadmap_horizon: roadmap_blocks.join("\n\n"),
  }
}

#[derive(Default)]
struct DigestAccumulator {
  sig_deltas: Vec<String>,
  added_sigs: Vec<String>,
  added_imports: Vec<String>,
  gov_totals: BTreeMap<String, i64>,
}

#[derive(Default)]
struct RustSurface {
  sigs: BTreeSet<String>,
  imports: BTreeSet<String>,
  gov: BTreeMap<String, i64>,
}

#[derive(Default)]
struct TsSurface {
  sigs: BTreeSet<String>,
  imports: BTreeSet<String>,
  gov: BTreeMap<String, i64>,
}

fn process_file_pair(
  norm: &str,
  pair: &FilePairInput,
  workspace_crates: &BTreeSet<String>,
  acc: &mut DigestAccumulator,
) {
  let include_sigs = pair.role == "prod";
  let include_imps = matches!(pair.role.as_str(), "prod" | "test");
  let include_gov = matches!(pair.role.as_str(), "prod" | "config") && !has_ext(norm, "md");

  if has_ext(norm, "rs") {
    let base = analyze_rust_surface(&pair.base_text, include_sigs, workspace_crates);
    let target = analyze_rust_surface(&pair.target_text, include_sigs, workspace_crates);
    record_set_deltas(
      (norm, &pair.role, include_imps),
      (&base.sigs, &target.sigs),
      (&base.imports, &target.imports),
      acc,
    );
    if include_gov {
      merge_gov_delta(&mut acc.gov_totals, &base.gov, &target.gov);
    }
  } else if has_ext(norm, "ts") {
    let base = analyze_ts_surface(norm, &pair.base_text, include_sigs);
    let target = analyze_ts_surface(norm, &pair.target_text, include_sigs);
    record_set_deltas(
      (norm, &pair.role, include_imps),
      (&base.sigs, &target.sigs),
      (&base.imports, &target.imports),
      acc,
    );
    if include_gov {
      merge_gov_delta(&mut acc.gov_totals, &base.gov, &target.gov);
    }
  } else if include_gov {
    update_config_governance(norm, &pair.base_text, &pair.target_text, &mut acc.gov_totals);
  }
}

fn record_set_deltas(
  meta: (&str, &str, bool),
  sigs: (&BTreeSet<String>, &BTreeSet<String>),
  imps: (&BTreeSet<String>, &BTreeSet<String>),
  acc: &mut DigestAccumulator,
) {
  let (norm, role, include_imps) = meta;
  for removed in sigs.0.difference(sigs.1) {
    acc.sig_deltas.push(format!("- {norm} :: {removed}"));
  }
  for added in sigs.1.difference(sigs.0) {
    acc.sig_deltas.push(format!("+ {norm} :: {added}"));
    acc.added_sigs.push(format!("{norm} :: {added}"));
  }
  if include_imps {
    for imp in imps.1.difference(imps.0) {
      acc.added_imports.push(format!("[{role}] {norm} -> {imp}"));
    }
  }
}

fn merge_gov_delta(
  totals: &mut BTreeMap<String, i64>,
  base: &BTreeMap<String, i64>,
  target: &BTreeMap<String, i64>,
) {
  let keys: BTreeSet<&String> = base.keys().chain(target.keys()).collect();
  for key in keys {
    let delta = target.get(key).copied().unwrap_or(0) - base.get(key).copied().unwrap_or(0);
    if delta != 0 {
      *totals.entry(key.clone()).or_insert(0) += delta;
    }
  }
}

fn analyze_rust_surface(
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

fn analyze_ts_surface(rel: &str, source: &str, include_sigs: bool) -> TsSurface {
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
        && crate::hygiene::is_allowed_ts_boundary_suppression(slice_span(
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

fn update_config_governance(
  norm: &str,
  base_text: &str,
  target_text: &str,
  gov_totals: &mut BTreeMap<String, i64>,
) {
  if norm == ".oxlintrc.json" {
    let delta =
      count_oxlint_estree_overrides(target_text) - count_oxlint_estree_overrides(base_text);
    if delta != 0 {
      *gov_totals.entry("oxlint_overrides".to_owned()).or_insert(0) += delta;
    }
  } else if norm.ends_with("mutants.toml") {
    let delta = count_mutants_exclusions(target_text) - count_mutants_exclusions(base_text);
    if delta != 0 {
      *gov_totals.entry("mutants_exclusions".to_owned()).or_insert(0) += delta;
    }
  } else if norm == ".cspell.json" || norm.starts_with("tools/dictionaries/") {
    let delta = count_nonempty_lines(target_text) - count_nonempty_lines(base_text);
    if delta != 0 {
      *gov_totals.entry("dictionary_entries".to_owned()).or_insert(0) += delta;
    }
  }
}

fn count_oxlint_estree_overrides(raw: &str) -> i64 {
  if raw.trim().is_empty() {
    return 0;
  }
  let Ok(val) = serde_json::from_str::<serde_json::Value>(&strip_jsonc_comments(raw)) else {
    return 0;
  };
  count_json_key(&val, "allowEstreeVisitors")
}

fn count_json_key(val: &serde_json::Value, target_key: &str) -> i64 {
  match val {
    serde_json::Value::Object(map) => {
      let here = i64::from(map.contains_key(target_key));
      here + map.values().map(|v| count_json_key(v, target_key)).sum::<i64>()
    }
    serde_json::Value::Array(arr) => arr.iter().map(|v| count_json_key(v, target_key)).sum(),
    _ => 0,
  }
}

fn count_mutants_exclusions(raw: &str) -> i64 {
  if raw.trim().is_empty() {
    return 0;
  }
  let Ok(val) = toml::from_str::<toml::Value>(raw) else {
    return 0;
  };
  let Some(table) = val.as_table() else {
    return 0;
  };
  table
    .iter()
    .filter(|(k, _)| k.starts_with("exclude_"))
    .map(|(_, v)| v.as_array().map_or(1, |arr| i64::try_from(arr.len()).unwrap_or(0)))
    .sum()
}

fn count_nonempty_lines(raw: &str) -> i64 {
  i64::try_from(raw.lines().filter(|ln| !ln.trim().is_empty()).count()).unwrap_or(0)
}

fn extract_rust_constants(rel: &str, source: &str) -> Vec<ExtractedConstant> {
  let Ok(parsed) = syn::parse_file(source) else {
    return Vec::new();
  };
  let mut out = Vec::new();
  for item in parsed.items {
    if let Item::Const(c) = item {
      let name = c.ident.to_string();
      if is_upper_const_name(&name)
        && let Some(val) = render_rust_scalar_expr(&c.expr)
        && val.len() <= MAX_CONST_VALUE_LEN
      {
        out.push(ExtractedConstant {
          path: rel.to_owned(),
          rendered: format!("{rel}: {name} = {val}"),
          name,
        });
      }
    }
  }
  out
}

fn render_rust_scalar_expr(expr: &Expr) -> Option<String> {
  match expr {
    Expr::Lit(el) => match &el.lit {
      Lit::Int(i) => Some(i.token().to_string()),
      Lit::Float(f) => Some(f.token().to_string()),
      Lit::Str(s) => Some(s.token().to_string()),
      _ => None,
    },
    Expr::Unary(u) if matches!(u.op, UnOp::Neg(_)) => {
      let inner = render_rust_scalar_expr(&u.expr)?;
      (!inner.starts_with('"')).then(|| format!("-{inner}"))
    }
    _ => None,
  }
}

fn extract_ts_constants(rel: &str, source: &str) -> Vec<ExtractedConstant> {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel) else {
    return Vec::new();
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  let mut out = Vec::new();

  for stmt in &parsed.program.body {
    let opt_var = if let Some(ModuleDeclaration::ExportDeclaration(exp)) =
      stmt.as_module_declaration()
      && let Declaration::VariableDeclaration(v) = &exp.declaration
    {
      Some(v)
    } else if let Some(Declaration::VariableDeclaration(v)) = stmt.as_declaration() {
      Some(v)
    } else {
      None
    };
    if let Some(var_decl) = opt_var
      && var_decl.kind == VariableDeclarationKind::Const
    {
      for declarator in &var_decl.declarations {
        if let Some(id) = declarator.id.get_binding_identifier()
          && is_upper_const_name(id.name.as_str())
          && let Some(init) = &declarator.init
          && let Some(val) = render_ts_scalar_expr(source, init)
          && val.len() <= MAX_CONST_VALUE_LEN
        {
          let name = id.name.to_string();
          out.push(ExtractedConstant {
            path: rel.to_owned(),
            rendered: format!("{rel}: {name} = {val}"),
            name,
          });
        }
      }
    }
  }
  out
}

fn render_ts_scalar_expr(source: &str, expr: &Expression<'_>) -> Option<String> {
  match expr {
    Expression::NumericLiteral(_) | Expression::StringLiteral(_) => {
      Some(slice_span(source, expr.span().start, expr.span().end).to_owned())
    }
    Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => {
      if matches!(u.argument, Expression::NumericLiteral(_)) {
        Some(slice_span(source, u.span.start, u.span.end).to_owned())
      } else {
        None
      }
    }
    _ => None,
  }
}

fn extract_active_roadmap_sections(
  markdown: &str,
  target_level: u8,
  heading_prefix: &str,
) -> Vec<String> {
  let ranges = find_heading_section_ranges(markdown, target_level, heading_prefix);
  let mut blocks = Vec::new();
  for (start, end) in ranges {
    let section = markdown[start..end].trim();
    if !section_has_unchecked_task(section) {
      continue;
    }
    let filtered = filter_active_phase_lines(section);
    let mut capped: Vec<String> = filtered.iter().take(MAX_ROADMAP_PHASE_LINES).cloned().collect();
    if filtered.len() > MAX_ROADMAP_PHASE_LINES {
      capped.push(format!(
        "  - ... (+{} more active lines in section)",
        filtered.len() - MAX_ROADMAP_PHASE_LINES
      ));
    }
    let closed = close_unbalanced_inline_markdown(&capped.join("\n"));
    if !closed.is_empty() {
      blocks.push(closed);
    }
    if blocks.len() >= MIN_ROADMAP_PHASES {
      break;
    }
  }
  blocks
}

fn find_heading_section_ranges(
  markdown: &str,
  target_level: u8,
  heading_prefix: &str,
) -> Vec<(usize, usize)> {
  let mut starts: Vec<(usize, bool)> = Vec::new();
  let mut cur_start: Option<(usize, u8)> = None;
  let mut cur_text = String::new();

  for (event, range) in MdParser::new_ext(markdown, Options::ENABLE_TASKLISTS).into_offset_iter() {
    match event {
      Event::Start(Tag::Heading { level, .. }) if heading_level_num(level) <= target_level => {
        cur_start = Some((range.start, heading_level_num(level)));
        cur_text.clear();
      }
      Event::End(TagEnd::Heading(level)) if heading_level_num(level) <= target_level => {
        if let Some((s, lvl)) = cur_start.take() {
          starts.push((s, lvl == target_level && cur_text.trim().starts_with(heading_prefix)));
        }
      }
      Event::Text(t) | Event::Code(t) if cur_start.is_some() => cur_text.push_str(&t),
      _ => {}
    }
  }

  let mut out = Vec::new();
  for (idx, &(start, matches_prefix)) in starts.iter().enumerate() {
    if matches_prefix {
      let end = starts.get(idx + 1).map_or(markdown.len(), |(next_s, _)| *next_s);
      out.push((start, end));
    }
  }
  out
}

const fn heading_level_num(level: HeadingLevel) -> u8 {
  match level {
    HeadingLevel::H1 => 1,
    HeadingLevel::H2 => 2,
    HeadingLevel::H3 => 3,
    HeadingLevel::H4 => 4,
    HeadingLevel::H5 => 5,
    HeadingLevel::H6 => 6,
  }
}

fn filter_active_phase_lines(section: &str) -> Vec<String> {
  let mut subsections: Vec<Vec<&str>> = Vec::new();
  let mut current: Vec<&str> = Vec::new();
  for line in section.lines() {
    if line.starts_with("### ") && !current.is_empty() {
      subsections.push(current);
      current = vec![line];
    } else {
      current.push(line);
    }
  }
  if !current.is_empty() {
    subsections.push(current);
  }

  let mut kept = Vec::new();
  for (sub_idx, sub) in subsections.iter().enumerate() {
    let sub_text = sub.join("\n");
    if sub_idx > 0 && !section_has_unchecked_task(&sub_text) {
      continue;
    }
    let mut skip_indent: Option<usize> = None;
    for &raw_line in sub {
      let stripped = raw_line.trim_start();
      if stripped.is_empty() {
        continue;
      }
      let indent = raw_line.len() - stripped.len();
      if stripped.starts_with("- [x] ") || stripped.starts_with("- [X] ") {
        skip_indent = Some(skip_indent.map_or(indent, |prev| prev.min(indent)));
        continue;
      }
      if let Some(limit) = skip_indent
        && indent > limit
        && !stripped.starts_with("- [ ] ")
        && !stripped.starts_with("## ")
        && !stripped.starts_with("### ")
      {
        continue;
      }
      skip_indent = None;
      kept.push(raw_line.to_owned());
    }
  }
  kept
}

fn section_has_unchecked_task(section: &str) -> bool {
  MdParser::new_ext(section, Options::ENABLE_TASKLISTS)
    .any(|ev| matches!(ev, Event::TaskListMarker(false)))
}

fn close_unbalanced_inline_markdown(text: &str) -> String {
  let mut out = text.to_owned();
  if out.matches('`').count() % 2 == 1 {
    out.push('`');
  }
  if out.matches("**").count() % 2 == 1 {
    out.push_str("**");
  }
  out
}

fn is_upper_const_name(name: &str) -> bool {
  name.len() >= MIN_CONST_NAME_LEN
    && name.chars().next().is_some_and(|ch| ch.is_ascii_uppercase())
    && name.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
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

fn elide_sig_middle(compact: &str) -> String {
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

fn truncate_chars(s: &str, max_chars: usize) -> String {
  s.chars().take(max_chars).collect()
}

fn slice_span(source: &str, start: u32, end: u32) -> &str {
  let s = usize::try_from(start).unwrap_or(0).min(source.len());
  let e = usize::try_from(end).unwrap_or(0).min(source.len());
  &source[s.min(e)..e]
}

#[cfg(test)]
#[path = "digest_test.rs"]
mod tests;
