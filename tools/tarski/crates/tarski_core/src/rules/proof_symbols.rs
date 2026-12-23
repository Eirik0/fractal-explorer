//! Bidirectional `docs/proofs/*.md` corpus loading, theorem parsing, and AST `**Symbols:**` parity.

use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{ClassElement, Declaration, ModuleDeclaration, Statement, TSSignature};
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser as MdParser, Tag, TagEnd};
use syn::{Fields, ImplItem, Item, ItemImpl, ItemTrait, TraitItem, Type};

use super::comments::is_test_like_path;
use super::test_attributes::{has_cfg_test_attributes, item_is_cfg_test};
use crate::config::{ProofsConfig, has_extension, line_number_at_offset};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError, normalize_relative_path};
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
    let document = self.by_id.get(proof_id)?;
    let theorem = document.theorems.iter().find(|t| t.slug == slug)?;
    Some((&document.path, theorem.heading_line, &theorem.title))
  }
}

pub(super) struct ProofDocument {
  pub(super) path: RepoPath,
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
  target_path: String,
  line: usize,
  raw_selectors: Vec<(String, usize)>,
}

enum ParagraphToken {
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
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<ProofCorpus, TarskiError> {
  let proofs_dir = proofs.normalized_dir();
  let proofs_prefix = proofs.dir_prefix();
  let mut by_id: BTreeMap<String, ProofDocument> = BTreeMap::new();
  for path in vfs.files() {
    let Some(rest) = path.as_str().strip_prefix(&proofs_prefix) else {
      continue;
    };
    if !has_extension(rest, "md") {
      continue;
    }
    let Some(proof_id) = parse_proof_id_from_relative_name(rest) else {
      diagnostics.push(Diagnostic::error(
        path,
        1,
        "proof-id",
        format!(
          "Proof filename '{path}' must live at `{proofs_dir}/<domain>_<NN>_<slug>.md` with a 2+ digit ID."
        ),
      ));
      continue;
    };
    if let Some(existing) = by_id.get(&proof_id) {
      diagnostics.push(Diagnostic::error(
        path,
        1,
        "proof-id",
        format!("Duplicate proof ID '{proof_id}' shared by '{}' and '{path}'.", existing.path),
      ));
      continue;
    }
    let content = vfs.read_utf8(path)?;
    let theorems = parse_proof_theorems(path, content, diagnostics);
    let theorem_slugs = theorems.iter().map(|t| t.slug.clone()).collect();
    by_id.insert(
      proof_id.clone(),
      ProofDocument { path: path.clone(), id: proof_id, theorem_slugs, theorems },
    );
  }
  Ok(ProofCorpus { by_id })
}

pub(crate) fn check_proof_symbol_parity(
  vfs: &RepoVfs,
  corpus: &ProofCorpus,
  proofs: &ProofsConfig,
  cited: &TheoremKeySet,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let marker = proofs.marker();
  let mut verifier = SymbolVerifier { vfs, proofs, cache: BTreeMap::new() };
  for document in corpus.by_id.values() {
    for theorem in &document.theorems {
      if !cited.contains(&(document.id.clone(), theorem.slug.clone())) {
        diagnostics.push(Diagnostic::error(
          &document.path,
          theorem.heading_line,
          "proof-symbol-parity",
          format!(
            "Theorem '## {}' (`{}#{}`) has 0 live `{marker}` citations in non-test source files.",
            theorem.title, document.id, theorem.slug
          ),
        ));
      }
      verifier.verify_theorem(&document.path, theorem, diagnostics)?;
    }
  }
  Ok(())
}

pub(crate) fn check_proof_document_symbols_file(
  vfs: &RepoVfs,
  corpus: &ProofCorpus,
  proofs: &ProofsConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let mut verifier = SymbolVerifier { vfs, proofs, cache: BTreeMap::new() };
  for document in corpus.by_id.values().filter(|document| &document.path == path) {
    for theorem in &document.theorems {
      verifier.verify_theorem(&document.path, theorem, diagnostics)?;
    }
  }
  Ok(())
}

pub(super) fn slugify_gfm(heading: &str) -> String {
  let mut out = String::with_capacity(heading.len());
  for character in heading.chars() {
    if character.is_alphanumeric() || character == '_' {
      out.extend(character.to_lowercase());
    } else if character == ' ' || character == '-' {
      out.push('-');
    }
  }
  out.trim_matches('-').to_owned()
}

impl SymbolVerifier<'_> {
  fn verify_theorem(
    &mut self,
    proof_path: &RepoPath,
    theorem: &TheoremSection,
    diagnostics: &mut Vec<Diagnostic>,
  ) -> Result<(), TarskiError> {
    if !theorem.symbols_seen {
      diagnostics.push(Diagnostic::error(
        proof_path,
        theorem.heading_line,
        "proof-symbol-parity",
        format!("Theorem '## {}' is missing a standardized `**Symbols:**` header.", theorem.title),
      ));
      return Ok(());
    }
    for (line, message) in &theorem.parse_errors {
      diagnostics.push(Diagnostic::error(
        proof_path,
        *line,
        "proof-symbol-parity",
        message.clone(),
      ));
    }

    for binding in &theorem.bindings {
      let Some(target_path) = self.vfs.find_file(&binding.target_path) else {
        diagnostics.push(Diagnostic::error(
          proof_path,
          binding.line,
          "proof-symbol-parity",
          format!(
            "`**Symbols:**` target file '{}' does not exist in the repository.",
            binding.target_path
          ),
        ));
        continue;
      };
      if is_test_like_path(target_path.as_str()) {
        diagnostics.push(Diagnostic::error(
          proof_path,
          binding.line,
          "proof-symbol-parity",
          format!(
            "`**Symbols:**` target '{target_path}' must be a non-test production source module."
          ),
        ));
        continue;
      }
      if !has_extension(target_path.as_str(), "rs") && !has_extension(target_path.as_str(), "ts") {
        let plain_prefix = self.proofs.plain_prefix();
        diagnostics.push(Diagnostic::error(
          proof_path,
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
        for (raw_selector, selector_line) in &binding.raw_selectors {
          check_selector(
            (proof_path, *selector_line),
            raw_selector,
            target_path.as_str(),
            index,
            diagnostics,
          );
        }
      }
    }
    Ok(())
  }
}

fn parse_proof_id_from_relative_name(rest: &str) -> Option<String> {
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
  in_paragraph: bool,
  paragraph_line: usize,
  in_strong: bool,
  strong_buffer: String,
  paragraph_tokens: Vec<ParagraphToken>,
}

fn parse_proof_theorems(
  path: &RepoPath,
  markdown: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Vec<TheoremSection> {
  let mut state = ProofParserState::default();
  for (event, range) in MdParser::new_ext(markdown, Options::all()).into_offset_iter() {
    match event {
      Event::Start(Tag::Heading { level, .. }) => {
        state.heading_level = Some(level);
        state.heading_line = line_number_at_offset(markdown, range.start);
        state.heading_text.clear();
      }
      Event::End(TagEnd::Heading(_)) => finish_proof_heading(path, &mut state, diagnostics),
      Event::Text(t) | Event::Code(t) if state.heading_level.is_some() => {
        state.heading_text.push_str(&t);
      }
      Event::Start(Tag::Paragraph) if !state.theorems.is_empty() => {
        state.in_paragraph = true;
        state.paragraph_line = line_number_at_offset(markdown, range.start);
        state.paragraph_tokens.clear();
      }
      Event::End(TagEnd::Paragraph) if state.in_paragraph => {
        state.in_paragraph = false;
        if let Some(current) = state.theorems.last_mut() {
          try_consume_symbols_paragraph(current, state.paragraph_line, &state.paragraph_tokens);
        }
      }
      Event::Start(Tag::Strong) if state.in_paragraph => {
        state.in_strong = true;
        state.strong_buffer.clear();
      }
      Event::End(TagEnd::Strong) if state.in_paragraph && state.in_strong => {
        state.in_strong = false;
        state
          .paragraph_tokens
          .push(ParagraphToken::Strong(std::mem::take(&mut state.strong_buffer)));
      }
      Event::Text(t) if state.in_paragraph => {
        if state.in_strong {
          state.strong_buffer.push_str(&t);
        } else {
          state.paragraph_tokens.push(ParagraphToken::Text(t.into_string()));
        }
      }
      Event::SoftBreak | Event::HardBreak if state.in_paragraph => {
        state.paragraph_tokens.push(ParagraphToken::Text(" ".to_owned()));
      }
      Event::Code(c) if state.in_paragraph => {
        let code_line = line_number_at_offset(markdown, range.start);
        state.paragraph_tokens.push(ParagraphToken::Code(c.into_string(), code_line));
      }
      _ => {}
    }
  }
  state.theorems
}

fn finish_proof_heading(
  path: &RepoPath,
  state: &mut ProofParserState,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(level) = state.heading_level.take() else {
    return;
  };
  let title = state.heading_text.trim().to_owned();
  let slug = slugify_gfm(&title);
  if !slug.is_empty() && !state.seen_slugs.insert(slug.clone()) {
    diagnostics.push(Diagnostic::error(
      path,
      state.heading_line,
      "proof-symbol-parity",
      format!("Duplicate heading anchor '#{slug}' in '{path}'; theorem headings must be unique."),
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
  paragraph_line: usize,
  tokens: &[ParagraphToken],
) {
  let Some(ParagraphToken::Strong(lead)) = tokens.first() else {
    return;
  };
  if lead.trim() != "Symbols:" && lead.trim() != "Symbols" {
    return;
  }
  if theorem.symbols_seen {
    theorem.parse_errors.push((
      paragraph_line,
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
  for token in &tokens[1..] {
    match token {
      ParagraphToken::Text(t) | ParagraphToken::Strong(t) => between_text.push_str(t),
      ParagraphToken::Code(code, code_line) => {
        let separator = between_text.trim().trim_start_matches(':').trim();
        if separator == "in" || separator.ends_with(" in") {
          if pending_selectors.is_empty() {
            theorem.parse_errors.push((
              *code_line,
              format!("Missing symbol selector(s) before `in \\`{code}\\`` in `**Symbols:**`."),
            ));
          } else {
            theorem.bindings.push(SymbolBinding {
              target_path: normalize_relative_path(code),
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
      paragraph_line,
      format!(
        "Unbound symbol selector(s) `{}` in `**Symbols:**`; follow every symbol group with `in \\`<repo-rel-path>\\``.",
        names.join("`, `")
      ),
    ));
  } else if theorem.bindings.is_empty() && theorem.parse_errors.is_empty() {
    theorem.parse_errors.push((
      paragraph_line,
      "Empty `**Symbols:**` header; declare `<Selector> in \\`<repo-rel-path>\\``.".to_owned(),
    ));
  }
}

fn looks_like_file_path_token(code: &str) -> bool {
  code.contains('/') || has_extension(code, "rs") || has_extension(code, "ts")
}

fn check_selector(
  location: (&RepoPath, usize),
  raw_selector: &str,
  target_path: &str,
  index: &FileSymbolIndex,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (proof_path, line) = location;
  let Some(expanded) = expand_symbol_selector(raw_selector) else {
    diagnostics.push(Diagnostic::error(
      proof_path,
      line,
      "proof-symbol-parity",
      format!(
        "Malformed `**Symbols:**` selector `{raw_selector}`; use `Item`, `Type::member`, or `Type::{{a, b}}`."
      ),
    ));
    return;
  };
  for selector in expanded {
    match selector {
      ExpandedSelector::Item(name) => {
        if !index.top_items.contains(&name) {
          diagnostics.push(Diagnostic::error(
            proof_path,
            line,
            "proof-symbol-parity",
            format!("Symbol `{name}` was not found as an AST item in `{target_path}`."),
          ));
        }
      }
      ExpandedSelector::Member { owner, member } => {
        let found =
          index.members_by_type.get(&owner).is_some_and(|members| members.contains(&member));
        if !found {
          diagnostics.push(Diagnostic::error(
            proof_path,
            line,
            "proof-symbol-parity",
            format!("Member `{owner}::{member}` was not found in `{target_path}`."),
          ));
        }
      }
    }
  }
}

fn expand_symbol_selector(raw: &str) -> Option<Vec<ExpandedSelector>> {
  let trimmed = raw.trim();
  if let Some((owner, tail)) = trimmed.split_once("::").or_else(|| trimmed.split_once('.')) {
    if !is_valid_symbol_identifier(owner) {
      return None;
    }
    if let Some(brace_inner) = tail.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
      let mut out = Vec::new();
      for part in brace_inner.split(',') {
        let member = part.trim().trim_start_matches('#');
        if !is_valid_symbol_identifier(member) {
          return None;
        }
        out.push(ExpandedSelector::Member { owner: owner.to_owned(), member: member.to_owned() });
      }
      return (!out.is_empty()).then_some(out);
    }
    let member = tail.trim_start_matches('#');
    return is_valid_symbol_identifier(member).then(|| {
      vec![ExpandedSelector::Member { owner: owner.to_owned(), member: member.to_owned() }]
    });
  }
  is_valid_symbol_identifier(trimmed).then(|| vec![ExpandedSelector::Item(trimmed.to_owned())])
}

fn is_valid_symbol_identifier(identifier: &str) -> bool {
  !identifier.is_empty()
    && identifier
      .chars()
      .next()
      .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
    && identifier.chars().all(|character| character.is_ascii_alphanumeric() || character == '_')
}

fn build_file_symbol_index(
  vfs: &RepoVfs,
  target_path: &RepoPath,
) -> Result<FileSymbolIndex, TarskiError> {
  let source = vfs.read_utf8(target_path)?;
  if has_extension(target_path.as_str(), "rs") {
    Ok(index_rust_symbols(source))
  } else if has_extension(target_path.as_str(), "ts") {
    Ok(index_ts_symbols(target_path.as_str(), source))
  } else {
    Ok(FileSymbolIndex::default())
  }
}

fn index_rust_symbols(source: &str) -> FileSymbolIndex {
  let mut index = FileSymbolIndex::default();
  if let Ok(parsed) = syn::parse_file(source) {
    collect_rust_items(&parsed.items, &mut index);
  }
  index
}

fn collect_rust_items(items: &[Item], index: &mut FileSymbolIndex) {
  for item in items {
    if item_is_cfg_test(item) {
      continue;
    }
    match item {
      Item::Const(i) => {
        index.top_items.insert(i.ident.to_string());
      }
      Item::Static(i) => {
        index.top_items.insert(i.ident.to_string());
      }
      Item::Fn(i) => {
        index.top_items.insert(i.sig.ident.to_string());
      }
      Item::Macro(i) => {
        if let Some(identifier) = &i.ident {
          index.top_items.insert(identifier.to_string());
        }
      }
      Item::Type(i) => {
        index.top_items.insert(i.ident.to_string());
      }
      Item::TraitAlias(i) => {
        index.top_items.insert(i.ident.to_string());
      }
      Item::Mod(i) => {
        index.top_items.insert(i.ident.to_string());
        if let Some((_, inner)) = &i.content {
          collect_rust_items(inner, index);
        }
      }
      Item::Struct(i) => index_rust_struct(i, index),
      Item::Enum(i) => index_rust_enum(i, index),
      Item::Trait(i) => index_rust_trait(i, index),
      Item::Impl(item_impl) => index_rust_impl(item_impl, index),
      _ => {}
    }
  }
}

fn index_rust_struct(item: &syn::ItemStruct, index: &mut FileSymbolIndex) {
  let owner = item.ident.to_string();
  index.top_items.insert(owner.clone());
  if let Fields::Named(named) = &item.fields {
    let entry = index.members_by_type.entry(owner).or_default();
    for field in &named.named {
      if let Some(field_name) = &field.ident {
        entry.insert(field_name.to_string());
      }
    }
  }
}

fn index_rust_enum(item: &syn::ItemEnum, index: &mut FileSymbolIndex) {
  let owner = item.ident.to_string();
  index.top_items.insert(owner.clone());
  let entry = index.members_by_type.entry(owner).or_default();
  for variant in &item.variants {
    entry.insert(variant.ident.to_string());
  }
}

fn index_rust_trait(item: &ItemTrait, index: &mut FileSymbolIndex) {
  let owner = item.ident.to_string();
  index.top_items.insert(owner.clone());
  let entry = index.members_by_type.entry(owner).or_default();
  for ti in &item.items {
    match ti {
      TraitItem::Fn(m) if !has_cfg_test_attributes(&m.attrs) => {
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

fn index_rust_impl(item_impl: &ItemImpl, index: &mut FileSymbolIndex) {
  let Some(owner) = extract_impl_base_identifier(&item_impl.self_ty) else {
    return;
  };
  let entry = index.members_by_type.entry(owner).or_default();
  for ii in &item_impl.items {
    match ii {
      ImplItem::Fn(m) if !has_cfg_test_attributes(&m.attrs) => {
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

fn extract_impl_base_identifier(rust_type: &Type) -> Option<String> {
  match rust_type {
    Type::Path(type_path) => type_path.path.segments.last().map(|s| s.ident.to_string()),
    Type::Paren(paren) => extract_impl_base_identifier(&paren.elem),
    Type::Group(group) => extract_impl_base_identifier(&group.elem),
    _ => None,
  }
}

fn index_ts_symbols(path: &str, source: &str) -> FileSymbolIndex {
  let mut index = FileSymbolIndex::default();
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path) else {
    return index;
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  for statement in &parsed.program.body {
    if let Some(declaration) = extract_ts_declaration(statement) {
      index_single_ts_declaration(declaration, &mut index);
    }
  }
  index
}

fn extract_ts_declaration<'a, 'b>(statement: &'b Statement<'a>) -> Option<&'b Declaration<'a>> {
  if let Some(ModuleDeclaration::ExportDeclaration(export)) = statement.as_module_declaration() {
    Some(&export.declaration)
  } else {
    statement.as_declaration()
  }
}

fn index_single_ts_declaration(declaration: &Declaration<'_>, index: &mut FileSymbolIndex) {
  match declaration {
    Declaration::FunctionDeclaration(f) => {
      if let Some(id) = &f.id {
        index.top_items.insert(id.name.to_string());
      }
    }
    Declaration::ClassDeclaration(cls) => {
      if let Some(id) = &cls.id {
        let owner = id.name.to_string();
        index.top_items.insert(owner.clone());
        let entry = index.members_by_type.entry(owner).or_default();
        for element in &cls.body.body {
          let property_key = match element {
            ClassElement::MethodDefinition(m) => Some(&m.key),
            ClassElement::PropertyDefinition(p) => Some(&p.key),
            _ => None,
          };
          if let Some(name) = property_key
            .and_then(oxc_ast::ast::PropertyKey::static_name)
            .and_then(oxc_ast::StaticPropertyName::into_cow_str)
          {
            entry.insert(name.trim_start_matches('#').to_owned());
          }
        }
      }
    }
    Declaration::TSInterfaceDeclaration(interface_declaration) => {
      let owner = interface_declaration.id.name.to_string();
      index.top_items.insert(owner.clone());
      let entry = index.members_by_type.entry(owner).or_default();
      for signature in &interface_declaration.body.body {
        let property_key = match signature {
          TSSignature::TSPropertySignature(p) => Some(&p.key),
          TSSignature::TSMethodSignature(m) => Some(&m.key),
          _ => None,
        };
        if let Some(name) = property_key
          .and_then(oxc_ast::ast::PropertyKey::static_name)
          .and_then(oxc_ast::StaticPropertyName::into_cow_str)
        {
          entry.insert(name.into_owned());
        }
      }
    }
    Declaration::TSTypeAliasDeclaration(t) => {
      index.top_items.insert(t.id.name.to_string());
    }
    Declaration::VariableDeclaration(v) => {
      for declarator in &v.declarations {
        if let Some(id) = declarator.id.get_binding_identifier() {
          index.top_items.insert(id.name.to_string());
        }
      }
    }
    _ => {}
  }
}

#[cfg(test)]
#[path = "proof_symbols_test.rs"]
mod tests;
