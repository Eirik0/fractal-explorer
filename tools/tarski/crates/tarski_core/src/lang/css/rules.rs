//! CSS rule verification: `!important`, duplicate properties/selectors, curated property
//! allowlist, modern unit/color hygiene, Recess property ordering, and `var(--*)` collection.
// cSpell:words cqmax cqmin hexdigit

use std::collections::BTreeSet;

use super::lexer::{CssToken, CssTokenKind};
use super::order::{is_known_css_property, recess_rank};
use super::parser::{CssDeclaration, CssNode, CssStylesheet};
use crate::config::line_number_at_offset;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TextEdit};
use crate::rules::text_fix::{
  LineIndex,
  claim_spanned_comment_start_line,
  permutation_crosses_barrier,
  permute_slots,
};

const LENGTH_UNITS: &[&str] = &[
  "cap", "ch", "cm", "cqb", "cqh", "cqi", "cqmax", "cqmin", "cqw", "dvh", "dvw", "em", "ex", "ic",
  "in", "lh", "lvh", "lvw", "mm", "pc", "pt", "px", "q", "rem", "rlh", "svh", "svw", "vh", "vmax",
  "vmin", "vw",
];

#[derive(Debug, Default)]
pub(super) struct CssVarUsage {
  pub(super) defined: BTreeSet<String>,
  pub(super) references: Vec<(String, ByteSpan)>,
}

struct CssRuleCtx<'a> {
  rel: &'a RepoPath,
  source: &'a str,
  lines: LineIndex,
  has_syntax_errors: bool,
  diags: &'a mut Vec<Diagnostic>,
}

impl CssRuleCtx<'_> {
  fn push(&mut self, span: ByteSpan, rule: &str, message: String) {
    let line = line_number_at_offset(self.source, span.start());
    self.diags.push(Diagnostic::error(self.rel, line, rule, message).with_span(span));
  }

  fn push_with_edits(&mut self, span: ByteSpan, rule: &str, message: String, edits: Vec<TextEdit>) {
    let line = line_number_at_offset(self.source, span.start());
    self
      .diags
      .push(Diagnostic::error(self.rel, line, rule, message).with_span(span).with_edits(edits));
  }
}

/// Analyze a parsed CSS stylesheet, pushing single-file diagnostics and returning `var(--*)` usage.
#[must_use]
pub(super) fn analyze_stylesheet(
  rel: &RepoPath,
  source: &str,
  sheet: &CssStylesheet,
  diags: &mut Vec<Diagnostic>,
) -> CssVarUsage {
  let mut ctx = CssRuleCtx {
    rel,
    source,
    lines: LineIndex::new(source),
    has_syntax_errors: !sheet.errors.is_empty(),
    diags,
  };
  for err in &sheet.errors {
    ctx.push(err.span, "css-syntax-error", err.message.clone());
  }
  let mut usage = CssVarUsage::default();
  check_node_container(&mut ctx, &sheet.items, &mut usage);
  usage
}

/// Collect all `--*` custom property names defined in `sheet` without running rule diagnostics.
pub(super) fn collect_defined_vars(sheet: &CssStylesheet, out: &mut BTreeSet<String>) {
  collect_defined_vars_in_nodes(&sheet.items, out);
}

/// Verify that every `var(--*)` reference resolves to a custom property defined in `all_defined`.
pub(super) fn check_var_parity(
  rel: &RepoPath,
  source: &str,
  references: &[(String, ByteSpan)],
  all_defined: &BTreeSet<String>,
  diags: &mut Vec<Diagnostic>,
) {
  for (name, span) in references {
    if !all_defined.contains(name) {
      let line = line_number_at_offset(source, span.start());
      diags.push(
        Diagnostic::error(
          rel,
          line,
          "css-var-parity",
          format!("Undefined CSS custom property `{name}` referenced in `var(...)`."),
        )
        .with_span(*span),
      );
    }
  }
}

fn collect_defined_vars_in_nodes(items: &[CssNode], out: &mut BTreeSet<String>) {
  for item in items {
    match item {
      CssNode::Rule(rule) => {
        for decl in &rule.declarations {
          if decl.name.starts_with("--") {
            out.insert(decl.name.clone());
          }
        }
        collect_defined_vars_in_nodes(&rule.nested, out);
      }
      CssNode::AtRule(at_rule) => {
        if at_rule.name == "property" {
          for tok in &at_rule.prelude {
            if let CssTokenKind::Ident(ident) = &tok.kind
              && ident.starts_with("--")
            {
              out.insert(ident.clone());
            }
          }
        }
        for decl in &at_rule.declarations {
          if decl.name.starts_with("--") {
            out.insert(decl.name.clone());
          }
        }
        collect_defined_vars_in_nodes(&at_rule.items, out);
      }
    }
  }
}

fn check_node_container(ctx: &mut CssRuleCtx<'_>, items: &[CssNode], usage: &mut CssVarUsage) {
  let mut seen_selectors = BTreeSet::new();
  for item in items {
    match item {
      CssNode::Rule(rule) => {
        let normalized = normalize_selector(&rule.selector);
        if !normalized.is_empty() && !seen_selectors.insert(normalized.clone()) {
          ctx.push(
            rule.selector_span,
            "css-duplicate-selector",
            format!("Duplicate CSS selector `{normalized}` in the same rule block."),
          );
        }
        check_declarations(ctx, Some(rule.block_open_end), &rule.declarations, &rule.nested, usage);
        check_node_container(ctx, &rule.nested, usage);
      }
      CssNode::AtRule(at_rule) => {
        if at_rule.name == "property" {
          for tok in &at_rule.prelude {
            if let CssTokenKind::Ident(ident) = &tok.kind
              && ident.starts_with("--")
            {
              usage.defined.insert(ident.clone());
            }
          }
        }
        check_declarations(
          ctx,
          at_rule.block_open_end,
          &at_rule.declarations,
          &at_rule.items,
          usage,
        );
        check_node_container(ctx, &at_rule.items, usage);
      }
    }
  }
}

struct RankedCssDecl<'a> {
  decl: &'a CssDeclaration,
  rank: usize,
}

fn check_declarations(
  ctx: &mut CssRuleCtx<'_>,
  block_open_end: Option<usize>,
  declarations: &[CssDeclaration],
  nested: &[CssNode],
  usage: &mut CssVarUsage,
) {
  let mut seen_props = BTreeSet::new();
  let mut has_duplicate_or_unknown = false;
  let mut prev_recess: Option<(usize, &str)> = None;
  let mut ranked_decls = Vec::new();
  let mut order_violations: Vec<(ByteSpan, String)> = Vec::new();

  for decl in declarations {
    let is_custom = decl.name.starts_with("--");
    let canonical = if is_custom { decl.name.clone() } else { decl.name.to_ascii_lowercase() };

    if is_custom {
      usage.defined.insert(decl.name.clone());
    }
    if !seen_props.insert(canonical.clone()) {
      has_duplicate_or_unknown = true;
      ctx.push(
        decl.name_span,
        "css-duplicate-property",
        format!("Duplicate CSS property `{}` in declaration block.", decl.name),
      );
    }
    if let Some(imp_span) = decl.important_span {
      ctx.push(
        imp_span,
        "css-no-important",
        format!("`!important` is forbidden on `{}`; resolve specificity cleanly.", decl.name),
      );
    }

    if !is_custom {
      if !is_known_css_property(&canonical) {
        has_duplicate_or_unknown = true;
        ctx.push(
          decl.name_span,
          "css-unknown-property",
          format!("Unknown or disallowed CSS property `{}`.", decl.name),
        );
      } else if let Some(rank) = recess_rank(&canonical) {
        if let Some((prev_rank, prev_name)) = prev_recess
          && rank < prev_rank
        {
          order_violations.push((
            decl.name_span,
            format!(
              "CSS property `{}` should precede `{prev_name}` (Recess property order).",
              decl.name
            ),
          ));
        } else {
          prev_recess = Some((rank, decl.name.as_str()));
        }
        ranked_decls.push(RankedCssDecl { decl, rank });
      }
    }
    check_value_tokens(ctx, is_custom, &decl.value_tokens, usage);
  }

  if order_violations.is_empty() {
    return;
  }

  let edits = if ctx.has_syntax_errors || has_duplicate_or_unknown {
    Vec::new()
  } else {
    build_css_recess_edits(ctx, block_open_end, declarations, nested, &ranked_decls)
  };
  for (span, message) in order_violations {
    ctx.push_with_edits(span, "css-property-order", message, edits.clone());
  }
}

fn build_css_recess_edits(
  ctx: &CssRuleCtx<'_>,
  block_open_end: Option<usize>,
  declarations: &[CssDeclaration],
  nested: &[CssNode],
  ranked: &[RankedCssDecl<'_>],
) -> Vec<TextEdit> {
  if ranked.len() < 2 {
    return Vec::new();
  }
  let mut order: Vec<usize> = (0..ranked.len()).collect();
  order.sort_by_key(|&idx| ranked[idx].rank);

  let line_bounds: Vec<(usize, usize)> = ranked
    .iter()
    .map(|entry| {
      let sp = entry.decl.decl_span;
      let end_last = sp.end().saturating_sub(1).max(sp.start());
      (ctx.lines.line_at_offset(sp.start()), ctx.lines.line_at_offset(end_last))
    })
    .collect();

  let line_distinct = line_bounds.windows(2).all(|w| w[0].1 < w[1].0)
    && ranked.iter().zip(&line_bounds).all(|(entry, &(s_line, e_line))| {
      let ls = ctx.lines.line_start(s_line);
      let le = ctx.lines.line_content_end(ctx.source, e_line);
      let lead_ok =
        ctx.source[ls..entry.decl.decl_span.start()].bytes().all(|b| b == b' ' || b == b'\t');
      let tail = ctx.source[entry.decl.decl_span.end().min(le)..le].trim();
      lead_ok && (tail.is_empty() || is_single_line_css_comment(tail))
    });

  if !line_distinct {
    return permute_same_line_css_decls(ctx.rel, ctx.source, ranked, &order);
  }

  let block_start = block_open_end.unwrap_or(0);
  let block_end = declarations
    .iter()
    .map(|d| d.decl_span.end())
    .chain(nested.iter().map(|n| n.span().end()))
    .max()
    .unwrap_or(block_start);
  let comment_spans = scan_css_comment_spans(ctx.source, block_start, block_end);
  let child_spans =
    build_expanded_css_child_spans(ctx, block_open_end, declarations, nested, &comment_spans);

  let mut slots = Vec::with_capacity(ranked.len());
  let mut unit_texts = Vec::with_capacity(ranked.len());
  let mut unit_start_lines = Vec::with_capacity(ranked.len());

  for (k, entry) in ranked.iter().enumerate() {
    let (s_line, e_line) = line_bounds[k];
    let floor_line = compute_css_decl_floor_line(
      &ctx.lines,
      block_open_end,
      &child_spans,
      entry.decl.decl_span.start(),
    );
    let unit_start_line =
      claim_spanned_comment_start_line(&ctx.lines, ctx.source, &comment_spans, s_line, floor_line);
    if unit_start_line < floor_line {
      return Vec::new();
    }
    unit_start_lines.push(unit_start_line);

    let slot_start = ctx.lines.line_start(unit_start_line);
    let slot_end = ctx.lines.line_content_end(ctx.source, e_line);
    slots.push(ByteSpan::new(slot_start, slot_end));

    let decl_end = entry.decl.decl_span.end();
    let unit_text = if entry.decl.has_semicolon {
      ctx.source[slot_start..slot_end].to_owned()
    } else {
      format!("{};{}", &ctx.source[slot_start..decl_end], &ctx.source[decl_end..slot_end])
    };
    unit_texts.push(unit_text);
  }

  for k in 1..ranked.len() {
    let prev_end_line = line_bounds[k - 1].1;
    let next_start_line = unit_start_lines[k];
    if has_unattached_css_comment_in_gap(
      &ctx.lines,
      &comment_spans,
      &child_spans,
      prev_end_line + 1,
      next_start_line.saturating_sub(1),
    ) && permutation_crosses_barrier(&order, k - 1)
    {
      return Vec::new();
    }
  }

  let sorted_texts: Vec<String> = order.iter().map(|&orig| unit_texts[orig].clone()).collect();
  permute_slots(ctx.rel, ctx.source, &slots, &sorted_texts)
}

fn permute_same_line_css_decls(
  rel: &RepoPath,
  source: &str,
  ranked: &[RankedCssDecl<'_>],
  order: &[usize],
) -> Vec<TextEdit> {
  let first_start = ranked[0].decl.decl_span.start();
  let last_end = ranked[ranked.len() - 1].decl.decl_span.end();
  if source[first_start..last_end].contains("/*") {
    return Vec::new();
  }
  let slots: Vec<ByteSpan> = ranked.iter().map(|r| r.decl.decl_span).collect();
  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&orig| {
      let sp = ranked[orig].decl.decl_span;
      let raw = &source[sp.start()..sp.end()];
      if ranked[orig].decl.has_semicolon { raw.to_owned() } else { format!("{raw};") }
    })
    .collect();
  permute_slots(rel, source, &slots, &sorted_texts)
}

fn build_expanded_css_child_spans(
  ctx: &CssRuleCtx<'_>,
  block_open_end: Option<usize>,
  declarations: &[CssDeclaration],
  nested: &[CssNode],
  comment_spans: &[ByteSpan],
) -> Vec<ByteSpan> {
  let mut raw: Vec<ByteSpan> = declarations.iter().map(|d| d.decl_span).collect();
  raw.extend(nested.iter().map(CssNode::span));
  raw.sort_by_key(|sp| sp.start());

  let base_floor =
    block_open_end.map_or(1, |off| ctx.lines.line_at_offset(off.saturating_sub(1)) + 1);
  let mut expanded = Vec::with_capacity(raw.len());
  for (idx, sp) in raw.iter().copied().enumerate() {
    let child_floor = if idx == 0 {
      base_floor
    } else {
      let prev = raw[idx - 1];
      let prev_end_last = prev.end().saturating_sub(1).max(prev.start());
      base_floor.max(ctx.lines.line_at_offset(prev_end_last) + 1)
    };
    let start_line = ctx.lines.line_at_offset(sp.start());
    let line_start = ctx.lines.line_start(start_line);
    let clean_lead = ctx.source[line_start..sp.start()].bytes().all(|b| b == b' ' || b == b'\t');
    let claimed_line = if clean_lead {
      claim_spanned_comment_start_line(
        &ctx.lines,
        ctx.source,
        comment_spans,
        start_line,
        child_floor,
      )
    } else {
      start_line
    };
    let new_start =
      if claimed_line < start_line { ctx.lines.line_start(claimed_line) } else { sp.start() };
    expanded.push(ByteSpan::new(new_start, sp.end()));
  }
  expanded
}

fn compute_css_decl_floor_line(
  lines: &LineIndex,
  block_open_end: Option<usize>,
  child_spans: &[ByteSpan],
  decl_start: usize,
) -> usize {
  let mut floor = block_open_end.map_or(1, |off| lines.line_at_offset(off.saturating_sub(1)) + 1);
  for child in child_spans {
    if child.end() <= decl_start {
      let end_last = child.end().saturating_sub(1).max(child.start());
      floor = floor.max(lines.line_at_offset(end_last) + 1);
    }
  }
  floor
}

fn has_unattached_css_comment_in_gap(
  lines: &LineIndex,
  comment_spans: &[ByteSpan],
  child_spans: &[ByteSpan],
  gap_start_line: usize,
  gap_end_line: usize,
) -> bool {
  if gap_start_line > gap_end_line {
    return false;
  }
  comment_spans.iter().any(|comment| {
    let c_line = lines.line_at_offset(comment.start());
    if c_line < gap_start_line || c_line > gap_end_line {
      return false;
    }
    !child_spans.iter().any(|child| {
      let ch_start = lines.line_at_offset(child.start());
      let ch_end = lines.line_at_offset(child.end().saturating_sub(1).max(child.start()));
      c_line >= ch_start && c_line <= ch_end
    })
  })
}

fn is_single_line_css_comment(trimmed: &str) -> bool {
  trimmed.starts_with("/*")
    && trimmed.ends_with("*/")
    && trimmed.len() >= 4
    && !trimmed[2..trimmed.len() - 2].contains("*/")
}

fn scan_css_comment_spans(source: &str, start_bound: usize, end_bound: usize) -> Vec<ByteSpan> {
  let bytes = source.as_bytes();
  let mut idx = start_bound.min(bytes.len());
  let limit = end_bound.min(bytes.len());
  let mut spans = Vec::new();
  while idx < limit {
    let ch = bytes[idx];
    if ch == b'/' && bytes.get(idx + 1) == Some(&b'*') {
      let start = idx;
      idx += 2;
      while idx + 1 < bytes.len() {
        if bytes[idx] == b'*' && bytes[idx + 1] == b'/' {
          idx += 2;
          break;
        }
        idx += 1;
      }
      spans.push(ByteSpan::new(start, idx.min(bytes.len())));
    } else if ch == b'"' || ch == b'\'' {
      idx += 1;
      while idx < bytes.len() {
        if bytes[idx] == b'\\' {
          idx = (idx + 2).min(bytes.len());
        } else if bytes[idx] == ch {
          idx += 1;
          break;
        } else {
          idx += 1;
        }
      }
    } else {
      idx += 1;
    }
  }
  spans
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum FnFrame {
  Math,
  ModernColor,
  Other,
  Url,
  Var { expecting_name: bool },
}

fn check_value_tokens(
  ctx: &mut CssRuleCtx<'_>,
  is_custom_prop: bool,
  tokens: &[CssToken],
  usage: &mut CssVarUsage,
) {
  let mut frames: Vec<FnFrame> = Vec::new();
  let mut modern_color_commas: Vec<bool> = Vec::new();

  for tok in tokens {
    record_var_ref(&mut frames, tok, usage);
    let in_url = frames.contains(&FnFrame::Url);
    let in_math = frames.contains(&FnFrame::Math);

    match &tok.kind {
      CssTokenKind::Function(raw_fn) => {
        frames.push(enter_function_frame(ctx, raw_fn, tok.span, &mut modern_color_commas));
      }
      CssTokenKind::LParen => frames.push(FnFrame::Other),
      CssTokenKind::RParen => {
        if frames.pop() == Some(FnFrame::ModernColor) {
          let _ = modern_color_commas.pop();
        }
      }
      CssTokenKind::Comma => {
        if matches!(frames.last(), Some(FnFrame::ModernColor))
          && let Some(reported) = modern_color_commas.last_mut()
          && !*reported
        {
          *reported = true;
          ctx.push(
            tok.span,
            "css-value-hygiene",
            "Legacy comma-separated `rgb()`/`hsl()` syntax is forbidden; use modern space-separated syntax."
              .to_owned(),
          );
        }
      }
      CssTokenKind::Dimension { number, unit } if !is_custom_prop && !in_math && !in_url => {
        let unit_lower = unit.to_ascii_lowercase();
        if is_zero_numeric(number) && LENGTH_UNITS.binary_search(&unit_lower.as_str()).is_ok() {
          ctx.push(
            tok.span,
            "css-value-hygiene",
            format!("Redundant length unit on zero value `{number}{unit}`; write unitless `0`."),
          );
        }
      }
      CssTokenKind::Hash(hex) if !in_url => check_hex_color(ctx, hex, tok.span),
      _ => {}
    }
  }
}

fn record_var_ref(frames: &mut [FnFrame], tok: &CssToken, usage: &mut CssVarUsage) {
  if let Some(FnFrame::Var { expecting_name }) = frames.last_mut()
    && *expecting_name
    && tok.kind != CssTokenKind::Whitespace
  {
    *expecting_name = false;
    if let CssTokenKind::Ident(ident) = &tok.kind
      && ident.starts_with("--")
    {
      usage.references.push((ident.clone(), tok.span));
    }
  }
}

fn enter_function_frame(
  ctx: &mut CssRuleCtx<'_>,
  raw_fn: &str,
  span: ByteSpan,
  modern_color_commas: &mut Vec<bool>,
) -> FnFrame {
  let lower = raw_fn.to_ascii_lowercase();
  if matches!(lower.as_str(), "rgba" | "hsla") {
    ctx.push(
      span,
      "css-value-hygiene",
      format!(
        "Legacy `{raw_fn}()` color function is forbidden; use space-separated `rgb(...)` or `hsl(...)`."
      ),
    );
  }
  match lower.as_str() {
    "calc" | "clamp" | "max" | "min" => FnFrame::Math,
    "hsl" | "rgb" => {
      modern_color_commas.push(false);
      FnFrame::ModernColor
    }
    "url" => FnFrame::Url,
    "var" => FnFrame::Var { expecting_name: true },
    _ => FnFrame::Other,
  }
}

fn check_hex_color(ctx: &mut CssRuleCtx<'_>, hex: &str, span: ByteSpan) {
  if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
    return;
  }
  if !matches!(hex.len(), 3 | 4 | 6 | 8) {
    ctx.push(
      span,
      "css-value-hygiene",
      format!("Invalid hex color `#{hex}`; expected 3, 4, 6, or 8 hex digits."),
    );
    return;
  }
  if hex.bytes().any(|b| b.is_ascii_uppercase()) {
    ctx.push(
      span,
      "css-value-hygiene",
      format!(
        "Uppercase hex color `#{hex}` is forbidden; use lowercase `#{}`.",
        hex.to_ascii_lowercase()
      ),
    );
    return;
  }
  if is_collapsible_hex(hex) {
    let short = shorten_hex(hex);
    ctx.push(
      span,
      "css-value-hygiene",
      format!("Longhand hex color `#{hex}` can be shortened to `#{short}`."),
    );
  }
}

fn is_collapsible_hex(hex: &str) -> bool {
  let bytes = hex.as_bytes();
  matches!(bytes.len(), 6 | 8) && bytes.as_chunks::<2>().0.iter().all(|pair| pair[0] == pair[1])
}

fn shorten_hex(hex: &str) -> String {
  hex.as_bytes().as_chunks::<2>().0.iter().map(|pair| char::from(pair[0])).collect()
}

fn is_zero_numeric(raw: &str) -> bool {
  let trimmed = raw.trim_start_matches(['+', '-']);
  if trimmed.is_empty() {
    return false;
  }
  let mantissa = trimmed.split(['e', 'E']).next().unwrap_or("");
  let mut saw_digit = false;
  for byte in mantissa.bytes() {
    if byte == b'0' {
      saw_digit = true;
    } else if byte != b'.' {
      return false;
    }
  }
  saw_digit
}

fn normalize_selector(raw: &str) -> String {
  let mut out = String::with_capacity(raw.len());
  let mut pending_space = false;
  for ch in raw.trim().chars() {
    if ch.is_ascii_whitespace() {
      pending_space = !out.is_empty();
      continue;
    }
    if ch == ',' {
      out.push_str(", ");
      pending_space = false;
      continue;
    }
    if pending_space && !out.ends_with(", ") {
      out.push(' ');
    }
    pending_space = false;
    out.push(ch);
  }
  out
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
