//! Bidirectional `docs/proofs/*.md` corpus loading, theorem parsing, and AST `**Symbols:**` parity.

use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{ClassElement, Declaration, ModuleDeclaration, Statement, TSSignature};
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser as MdParser, Tag, TagEnd};
use syn::{Fields, ImplItem, Item, ItemImpl, ItemTrait, TraitItem, Type};

use super::comments::is_test_like_path;
use super::rust_cfg::{has_cfg_test_attrs, item_is_cfg_test};
use crate::config::{ProofsConfig, has_ext, line_number_at_offset};
use crate::diagnostics::{Diagnostic, LintError, RepoPath, normalize_rel_path};
use crate::vfs::RepoVfs;

pub(super) type TheoremKeySet = BTreeSet<(String, String)>;

#[derive(Default)]
pub(crate) struct ProofCorpus {
  pub(super) by_id: BTreeMap<String, ProofDocument>,
}

impl ProofCorpus {
  pub(super) fn resolve_target(
    &self,
    proof_id: &str,
    slug: &str,
  ) -> Option<(&RepoPath, usize, &str)> {
    let doc = self.by_id.get(proof_id)?;
    let theorem = doc.theorems.iter().find(|t| t.slug == slug)?;
    Some((&doc.rel_path, theorem.heading_line, &theorem.title))
  }
}

pub(super) struct ProofDocument {
  pub(super) rel_path: RepoPath,
  pub(super) id: String,
  pub(super) theorem_slugs: BTreeSet<String>,
  pub(super) theorems: Vec<TheoremSection>,
}

pub(super) struct TheoremSection {
  heading_line: usize,
  title: String,
  slug: String,
  symbols_seen: bool,
  bindings: Vec<SymbolBinding>,
  parse_errors: Vec<(usize, String)>,
}

struct SymbolBinding {
  target_rel: String,
  line: usize,
  raw_selectors: Vec<(String, usize)>,
}

enum ParaToken {
  Code(String, usize),
  Strong(String),
  Text(String),
}

#[derive(Default)]
struct FileSymbolIndex {
  top_items: BTreeSet<String>,
  members_by_type: BTreeMap<String, BTreeSet<String>>,
}

enum ExpandedSelector {
  Item(String),
  Member { owner: String, member: String },
}

struct SymbolVerifier<'a> {
  vfs: &'a RepoVfs,
  proofs: &'a ProofsConfig,
  cache: BTreeMap<RepoPath, FileSymbolIndex>,
}

pub(crate) fn load_proof_corpus(
  vfs: &RepoVfs,
  proofs: &ProofsConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<ProofCorpus, LintError> {
  let proofs_dir = proofs.normalized_dir();
  let proofs_prefix = proofs.dir_prefix();
  let mut by_id: BTreeMap<String, ProofDocument> = BTreeMap::new();
  for rel in vfs.files() {
    let Some(rest) = rel.as_str().strip_prefix(&proofs_prefix) else {
      continue;
    };
    if !has_ext(rest, "md") {
      continue;
    }
    let Some(proof_id) = parse_proof_id_from_rel_name(rest) else {
      diags.push(Diagnostic::error(
        rel,
        1,
        "proof-id",
        format!(
          "Proof filename '{rel}' must live at `{proofs_dir}/<domain>_<NN>_<slug>.md` with a 2+ digit ID."
        ),
      ));
      continue;
    };
    if let Some(existing) = by_id.get(&proof_id) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "proof-id",
        format!("Duplicate proof ID '{proof_id}' shared by '{}' and '{rel}'.", existing.rel_path),
      ));
      continue;
    }
    let content = vfs.read_utf8(rel)?;
    let theorems = parse_proof_theorems(rel, content, diags);
    let theorem_slugs = theorems.iter().map(|t| t.slug.clone()).collect();
    by_id.insert(
      proof_id.clone(),
      ProofDocument { rel_path: rel.clone(), id: proof_id, theorem_slugs, theorems },
    );
  }
  Ok(ProofCorpus { by_id })
}

pub(crate) fn check_proof_symbol_parity(
  vfs: &RepoVfs,
  corpus: &ProofCorpus,
  proofs: &ProofsConfig,
  cited: &TheoremKeySet,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let marker = proofs.marker();
  let mut verifier = SymbolVerifier { vfs, proofs, cache: BTreeMap::new() };
  for doc in corpus.by_id.values() {
    for theorem in &doc.theorems {
      if !cited.contains(&(doc.id.clone(), theorem.slug.clone())) {
        diags.push(Diagnostic::error(
          &doc.rel_path,
          theorem.heading_line,
          "proof-symbol-parity",
          format!(
            "Theorem '## {}' (`{}#{}`) has 0 live `{marker}` citations in non-test source files.",
            theorem.title, doc.id, theorem.slug
          ),
        ));
      }
      verifier.verify_theorem(&doc.rel_path, theorem, diags)?;
    }
  }
  Ok(())
}

pub(crate) fn check_proof_document_symbols_file(
  vfs: &RepoVfs,
  corpus: &ProofCorpus,
  proofs: &ProofsConfig,
  rel_path: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let mut verifier = SymbolVerifier { vfs, proofs, cache: BTreeMap::new() };
  for doc in corpus.by_id.values().filter(|doc| &doc.rel_path == rel_path) {
    for theorem in &doc.theorems {
      verifier.verify_theorem(&doc.rel_path, theorem, diags)?;
    }
  }
  Ok(())
}

pub(super) fn slugify_gfm(heading: &str) -> String {
  let mut out = String::with_capacity(heading.len());
  for ch in heading.chars() {
    if ch.is_alphanumeric() || ch == '_' {
      out.extend(ch.to_lowercase());
    } else if ch == ' ' || ch == '-' {
      out.push('-');
    }
  }
  out.trim_matches('-').to_owned()
}

impl SymbolVerifier<'_> {
  fn verify_theorem(
    &mut self,
    proof_rel: &RepoPath,
    theorem: &TheoremSection,
    diags: &mut Vec<Diagnostic>,
  ) -> Result<(), LintError> {
    if !theorem.symbols_seen {
      diags.push(Diagnostic::error(
        proof_rel,
        theorem.heading_line,
        "proof-symbol-parity",
        format!("Theorem '## {}' is missing a standardized `**Symbols:**` header.", theorem.title),
      ));
      return Ok(());
    }
    for (line, msg) in &theorem.parse_errors {
      diags.push(Diagnostic::error(proof_rel, *line, "proof-symbol-parity", msg.clone()));
    }

    for binding in &theorem.bindings {
      let Some(target_path) = self.vfs.find_file(&binding.target_rel) else {
        diags.push(Diagnostic::error(
          proof_rel,
          binding.line,
          "proof-symbol-parity",
          format!(
            "`**Symbols:**` target file '{}' does not exist in the repository.",
            binding.target_rel
          ),
        ));
        continue;
      };
      if is_test_like_path(target_path.as_str()) {
        diags.push(Diagnostic::error(
          proof_rel,
          binding.line,
          "proof-symbol-parity",
          format!(
            "`**Symbols:**` target '{target_path}' must be a non-test production source module."
          ),
        ));
        continue;
      }
      if !has_ext(target_path.as_str(), "rs") && !has_ext(target_path.as_str(), "ts") {
        let plain_prefix = self.proofs.plain_prefix();
        diags.push(Diagnostic::error(
          proof_rel,
          binding.line,
          "proof-symbol-parity",
          format!(
            "`**Symbols:**` target '{target_path}' has an unsupported extension; AST symbol parity supports `.rs` and `.ts` modules (use `# {plain_prefix}<id>#<slug>` for Python citations)."
          ),
        ));
        continue;
      }
      if !self.cache.contains_key(target_path) {
        let index = build_file_symbol_index(self.vfs, target_path)?;
        self.cache.insert(target_path.clone(), index);
      }
      if let Some(index) = self.cache.get(target_path) {
        for (raw_sel, sel_line) in &binding.raw_selectors {
          check_selector((proof_rel, *sel_line), raw_sel, target_path.as_str(), index, diags);
        }
      }
    }
    Ok(())
  }
}

fn parse_proof_id_from_rel_name(rest: &str) -> Option<String> {
  if rest.contains('/') {
    return None;
  }
  let stem = rest.strip_suffix(".md")?;
  let (domain, after_domain) = stem.split_once('_')?;
  let (digits, tail) = after_domain.split_once('_')?;
  let valid = !domain.is_empty()
    && domain.chars().all(|c| c.is_ascii_lowercase())
    && digits.len() >= 2
    && digits.chars().all(|c| c.is_ascii_digit())
    && !tail.is_empty();
  valid.then(|| format!("{domain}_{digits}"))
}

#[derive(Default)]
struct ProofParserState {
  theorems: Vec<TheoremSection>,
  seen_slugs: BTreeSet<String>,
  heading_level: Option<HeadingLevel>,
  heading_line: usize,
  heading_text: String,
  in_para: bool,
  para_line: usize,
  in_strong: bool,
  strong_buf: String,
  para_tokens: Vec<ParaToken>,
}

fn parse_proof_theorems(
  rel: &RepoPath,
  markdown: &str,
  diags: &mut Vec<Diagnostic>,
) -> Vec<TheoremSection> {
  let mut state = ProofParserState::default();
  for (event, range) in MdParser::new_ext(markdown, Options::all()).into_offset_iter() {
    match event {
      Event::Start(Tag::Heading { level, .. }) => {
        state.heading_level = Some(level);
        state.heading_line = line_number_at_offset(markdown, range.start);
        state.heading_text.clear();
      }
      Event::End(TagEnd::Heading(_)) => finish_proof_heading(rel, &mut state, diags),
      Event::Text(t) | Event::Code(t) if state.heading_level.is_some() => {
        state.heading_text.push_str(&t);
      }
      Event::Start(Tag::Paragraph) if !state.theorems.is_empty() => {
        state.in_para = true;
        state.para_line = line_number_at_offset(markdown, range.start);
        state.para_tokens.clear();
      }
      Event::End(TagEnd::Paragraph) if state.in_para => {
        state.in_para = false;
        if let Some(current) = state.theorems.last_mut() {
          try_consume_symbols_paragraph(current, state.para_line, &state.para_tokens);
        }
      }
      Event::Start(Tag::Strong) if state.in_para => {
        state.in_strong = true;
        state.strong_buf.clear();
      }
      Event::End(TagEnd::Strong) if state.in_para && state.in_strong => {
        state.in_strong = false;
        state.para_tokens.push(ParaToken::Strong(std::mem::take(&mut state.strong_buf)));
      }
      Event::Text(t) if state.in_para => {
        if state.in_strong {
          state.strong_buf.push_str(&t);
        } else {
          state.para_tokens.push(ParaToken::Text(t.into_string()));
        }
      }
      Event::SoftBreak | Event::HardBreak if state.in_para => {
        state.para_tokens.push(ParaToken::Text(" ".to_owned()));
      }
      Event::Code(c) if state.in_para => {
        let code_line = line_number_at_offset(markdown, range.start);
        state.para_tokens.push(ParaToken::Code(c.into_string(), code_line));
      }
      _ => {}
    }
  }
  state.theorems
}

fn finish_proof_heading(rel: &RepoPath, state: &mut ProofParserState, diags: &mut Vec<Diagnostic>) {
  let Some(level) = state.heading_level.take() else {
    return;
  };
  let title = state.heading_text.trim().to_owned();
  let slug = slugify_gfm(&title);
  if !slug.is_empty() && !state.seen_slugs.insert(slug.clone()) {
    diags.push(Diagnostic::error(
      rel,
      state.heading_line,
      "proof-symbol-parity",
      format!("Duplicate heading anchor '#{slug}' in '{rel}'; theorem headings must be unique."),
    ));
  }
  if level == HeadingLevel::H2 {
    state.theorems.push(TheoremSection {
      heading_line: state.heading_line,
      title,
      slug,
      symbols_seen: false,
      bindings: Vec::new(),
      parse_errors: Vec::new(),
    });
  }
}

fn try_consume_symbols_paragraph(
  theorem: &mut TheoremSection,
  para_line: usize,
  tokens: &[ParaToken],
) {
  let Some(ParaToken::Strong(lead)) = tokens.first() else {
    return;
  };
  if lead.trim() != "Symbols:" && lead.trim() != "Symbols" {
    return;
  }
  if theorem.symbols_seen {
    theorem.parse_errors.push((
      para_line,
      format!(
        "Duplicate `**Symbols:**` paragraph in theorem '## {}'; consolidate all symbol bindings into one header.",
        theorem.title
      ),
    ));
    return;
  }
  theorem.symbols_seen = true;

  let mut pending_selectors: Vec<(String, usize)> = Vec::new();
  let mut between_text = String::new();
  for tok in &tokens[1..] {
    match tok {
      ParaToken::Text(t) | ParaToken::Strong(t) => between_text.push_str(t),
      ParaToken::Code(code, code_line) => {
        let sep = between_text.trim().trim_start_matches(':').trim();
        if sep == "in" || sep.ends_with(" in") {
          if pending_selectors.is_empty() {
            theorem.parse_errors.push((
              *code_line,
              format!("Missing symbol selector(s) before `in \\`{code}\\`` in `**Symbols:**`."),
            ));
          } else {
            theorem.bindings.push(SymbolBinding {
              target_rel: normalize_rel_path(code),
              line: *code_line,
              raw_selectors: std::mem::take(&mut pending_selectors),
            });
          }
        } else if looks_like_file_path_token(code) {
          theorem.parse_errors.push((
            *code_line,
            format!(
              "File path `{code}` in `**Symbols:**` must bind selectors via `<selectors> in \\`{code}\\``."
            ),
          ));
        } else {
          pending_selectors.push((code.clone(), *code_line));
        }
        between_text.clear();
      }
    }
  }

  if !pending_selectors.is_empty() {
    let names: Vec<&str> = pending_selectors.iter().map(|(s, _)| s.as_str()).collect();
    theorem.parse_errors.push((
      para_line,
      format!(
        "Unbound symbol selector(s) `{}` in `**Symbols:**`; follow every symbol group with `in \\`<repo-rel-path>\\``.",
        names.join("`, `")
      ),
    ));
  } else if theorem.bindings.is_empty() && theorem.parse_errors.is_empty() {
    theorem.parse_errors.push((
      para_line,
      "Empty `**Symbols:**` header; declare `<Selector> in \\`<repo-rel-path>\\``.".to_owned(),
    ));
  }
}

fn looks_like_file_path_token(code: &str) -> bool {
  code.contains('/') || has_ext(code, "rs") || has_ext(code, "ts")
}

fn check_selector(
  loc: (&RepoPath, usize),
  raw_selector: &str,
  target_rel: &str,
  index: &FileSymbolIndex,
  diags: &mut Vec<Diagnostic>,
) {
  let (proof_rel, line) = loc;
  let Some(expanded) = expand_symbol_selector(raw_selector) else {
    diags.push(Diagnostic::error(
      proof_rel,
      line,
      "proof-symbol-parity",
      format!(
        "Malformed `**Symbols:**` selector `{raw_selector}`; use `Item`, `Type::member`, or `Type::{{a, b}}`."
      ),
    ));
    return;
  };
  for sel in expanded {
    match sel {
      ExpandedSelector::Item(name) => {
        if !index.top_items.contains(&name) {
          diags.push(Diagnostic::error(
            proof_rel,
            line,
            "proof-symbol-parity",
            format!("Symbol `{name}` was not found as an AST item in `{target_rel}`."),
          ));
        }
      }
      ExpandedSelector::Member { owner, member } => {
        let found =
          index.members_by_type.get(&owner).is_some_and(|members| members.contains(&member));
        if !found {
          diags.push(Diagnostic::error(
            proof_rel,
            line,
            "proof-symbol-parity",
            format!("Member `{owner}::{member}` was not found in `{target_rel}`."),
          ));
        }
      }
    }
  }
}

fn expand_symbol_selector(raw: &str) -> Option<Vec<ExpandedSelector>> {
  let trimmed = raw.trim();
  if let Some((owner, tail)) = trimmed.split_once("::").or_else(|| trimmed.split_once('.')) {
    if !is_valid_symbol_ident(owner) {
      return None;
    }
    if let Some(brace_inner) = tail.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
      let mut out = Vec::new();
      for part in brace_inner.split(',') {
        let member = part.trim().trim_start_matches('#');
        if !is_valid_symbol_ident(member) {
          return None;
        }
        out.push(ExpandedSelector::Member { owner: owner.to_owned(), member: member.to_owned() });
      }
      return (!out.is_empty()).then_some(out);
    }
    let member = tail.trim_start_matches('#');
    return is_valid_symbol_ident(member).then(|| {
      vec![ExpandedSelector::Member { owner: owner.to_owned(), member: member.to_owned() }]
    });
  }
  is_valid_symbol_ident(trimmed).then(|| vec![ExpandedSelector::Item(trimmed.to_owned())])
}

fn is_valid_symbol_ident(ident: &str) -> bool {
  !ident.is_empty()
    && ident.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
    && ident.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn build_file_symbol_index(
  vfs: &RepoVfs,
  target_rel: &RepoPath,
) -> Result<FileSymbolIndex, LintError> {
  let source = vfs.read_utf8(target_rel)?;
  if has_ext(target_rel.as_str(), "rs") {
    Ok(index_rust_symbols(source))
  } else if has_ext(target_rel.as_str(), "ts") {
    Ok(index_ts_symbols(target_rel.as_str(), source))
  } else {
    Ok(FileSymbolIndex::default())
  }
}

fn index_rust_symbols(source: &str) -> FileSymbolIndex {
  let mut idx = FileSymbolIndex::default();
  if let Ok(parsed) = syn::parse_file(source) {
    collect_rust_items(&parsed.items, &mut idx);
  }
  idx
}

fn collect_rust_items(items: &[Item], idx: &mut FileSymbolIndex) {
  for item in items {
    if item_is_cfg_test(item) {
      continue;
    }
    match item {
      Item::Const(i) => {
        idx.top_items.insert(i.ident.to_string());
      }
      Item::Static(i) => {
        idx.top_items.insert(i.ident.to_string());
      }
      Item::Fn(i) => {
        idx.top_items.insert(i.sig.ident.to_string());
      }
      Item::Macro(i) => {
        if let Some(ident) = &i.ident {
          idx.top_items.insert(ident.to_string());
        }
      }
      Item::Type(i) => {
        idx.top_items.insert(i.ident.to_string());
      }
      Item::TraitAlias(i) => {
        idx.top_items.insert(i.ident.to_string());
      }
      Item::Mod(i) => {
        idx.top_items.insert(i.ident.to_string());
        if let Some((_, inner)) = &i.content {
          collect_rust_items(inner, idx);
        }
      }
      Item::Struct(i) => index_rust_struct(i, idx),
      Item::Enum(i) => index_rust_enum(i, idx),
      Item::Trait(i) => index_rust_trait(i, idx),
      Item::Impl(imp) => index_rust_impl(imp, idx),
      _ => {}
    }
  }
}

fn index_rust_struct(item: &syn::ItemStruct, idx: &mut FileSymbolIndex) {
  let owner = item.ident.to_string();
  idx.top_items.insert(owner.clone());
  if let Fields::Named(named) = &item.fields {
    let entry = idx.members_by_type.entry(owner).or_default();
    for field in &named.named {
      if let Some(fid) = &field.ident {
        entry.insert(fid.to_string());
      }
    }
  }
}

fn index_rust_enum(item: &syn::ItemEnum, idx: &mut FileSymbolIndex) {
  let owner = item.ident.to_string();
  idx.top_items.insert(owner.clone());
  let entry = idx.members_by_type.entry(owner).or_default();
  for variant in &item.variants {
    entry.insert(variant.ident.to_string());
  }
}

fn index_rust_trait(item: &ItemTrait, idx: &mut FileSymbolIndex) {
  let owner = item.ident.to_string();
  idx.top_items.insert(owner.clone());
  let entry = idx.members_by_type.entry(owner).or_default();
  for ti in &item.items {
    match ti {
      TraitItem::Fn(m) if !has_cfg_test_attrs(&m.attrs) => {
        entry.insert(m.sig.ident.to_string());
      }
      TraitItem::Const(c) => {
        entry.insert(c.ident.to_string());
      }
      TraitItem::Type(t) => {
        entry.insert(t.ident.to_string());
      }
      _ => {}
    }
  }
}

fn index_rust_impl(imp: &ItemImpl, idx: &mut FileSymbolIndex) {
  let Some(owner) = extract_impl_base_ident(&imp.self_ty) else {
    return;
  };
  let entry = idx.members_by_type.entry(owner).or_default();
  for ii in &imp.items {
    match ii {
      ImplItem::Fn(m) if !has_cfg_test_attrs(&m.attrs) => {
        entry.insert(m.sig.ident.to_string());
      }
      ImplItem::Const(c) => {
        entry.insert(c.ident.to_string());
      }
      ImplItem::Type(t) => {
        entry.insert(t.ident.to_string());
      }
      _ => {}
    }
  }
}

fn extract_impl_base_ident(ty: &Type) -> Option<String> {
  match ty {
    Type::Path(type_path) => type_path.path.segments.last().map(|s| s.ident.to_string()),
    Type::Paren(paren) => extract_impl_base_ident(&paren.elem),
    Type::Group(group) => extract_impl_base_ident(&group.elem),
    _ => None,
  }
}

fn index_ts_symbols(rel: &str, source: &str) -> FileSymbolIndex {
  let mut idx = FileSymbolIndex::default();
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel) else {
    return idx;
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  for stmt in &parsed.program.body {
    if let Some(decl) = extract_ts_decl(stmt) {
      index_single_ts_decl(decl, &mut idx);
    }
  }
  idx
}

fn extract_ts_decl<'a, 'b>(stmt: &'b Statement<'a>) -> Option<&'b Declaration<'a>> {
  if let Some(ModuleDeclaration::ExportDeclaration(exp)) = stmt.as_module_declaration() {
    Some(&exp.declaration)
  } else {
    stmt.as_declaration()
  }
}

fn index_single_ts_decl(decl: &Declaration<'_>, idx: &mut FileSymbolIndex) {
  match decl {
    Declaration::FunctionDeclaration(f) => {
      if let Some(id) = &f.id {
        idx.top_items.insert(id.name.to_string());
      }
    }
    Declaration::ClassDeclaration(cls) => {
      if let Some(id) = &cls.id {
        let owner = id.name.to_string();
        idx.top_items.insert(owner.clone());
        let entry = idx.members_by_type.entry(owner).or_default();
        for elem in &cls.body.body {
          let opt_key = match elem {
            ClassElement::MethodDefinition(m) => Some(&m.key),
            ClassElement::PropertyDefinition(p) => Some(&p.key),
            _ => None,
          };
          if let Some(name) = opt_key
            .and_then(oxc_ast::ast::PropertyKey::static_name)
            .and_then(oxc_ast::StaticPropertyName::into_cow_str)
          {
            entry.insert(name.trim_start_matches('#').to_owned());
          }
        }
      }
    }
    Declaration::TSInterfaceDeclaration(interface_decl) => {
      let owner = interface_decl.id.name.to_string();
      idx.top_items.insert(owner.clone());
      let entry = idx.members_by_type.entry(owner).or_default();
      for sig in &interface_decl.body.body {
        let opt_key = match sig {
          TSSignature::TSPropertySignature(p) => Some(&p.key),
          TSSignature::TSMethodSignature(m) => Some(&m.key),
          _ => None,
        };
        if let Some(name) = opt_key
          .and_then(oxc_ast::ast::PropertyKey::static_name)
          .and_then(oxc_ast::StaticPropertyName::into_cow_str)
        {
          entry.insert(name.into_owned());
        }
      }
    }
    Declaration::TSTypeAliasDeclaration(t) => {
      idx.top_items.insert(t.id.name.to_string());
    }
    Declaration::VariableDeclaration(v) => {
      for declarator in &v.declarations {
        if let Some(id) = declarator.id.get_binding_identifier() {
          idx.top_items.insert(id.name.to_string());
        }
      }
    }
    _ => {}
  }
}

#[cfg(test)]
#[path = "proof_symbols_test.rs"]
mod tests;
