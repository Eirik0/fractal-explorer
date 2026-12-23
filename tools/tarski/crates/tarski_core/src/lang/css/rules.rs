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

struct CssRuleContext<'a> {
  path: &'a RepoPath,
  source: &'a str,
  lines: LineIndex,
  has_syntax_errors: bool,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl CssRuleContext<'_> {
  fn push(&mut self, span: ByteSpan, rule: &str, message: String) {
    let line = line_number_at_offset(self.source, span.start());
    self.diagnostics.push(Diagnostic::error(self.path, line, rule, message).with_span(span));
  }

  fn push_with_edits(&mut self, span: ByteSpan, rule: &str, message: String, edits: Vec<TextEdit>) {
    let line = line_number_at_offset(self.source, span.start());
    self
      .diagnostics
      .push(Diagnostic::error(self.path, line, rule, message).with_span(span).with_edits(edits));
  }
}

/// Analyze a parsed CSS stylesheet, pushing single-file diagnostics and returning `var(--*)` usage.
#[must_use]
pub(super) fn analyze_stylesheet(
  path: &RepoPath,
  source: &str,
  sheet: &CssStylesheet,
  diagnostics: &mut Vec<Diagnostic>,
) -> CssVarUsage {
  let mut context = CssRuleContext {
    path,
    source,
    lines: LineIndex::new(source),
    has_syntax_errors: !sheet.errors.is_empty(),
    diagnostics,
  };
  for error in &sheet.errors {
    context.push(error.span, "css-syntax-error", error.message.clone());
  }
  let mut usage = CssVarUsage::default();
  check_node_container(&mut context, &sheet.items, &mut usage);
  usage
}

/// Collect all `--*` custom property names defined in `sheet` without running rule diagnostics.
pub(super) fn collect_defined_vars(sheet: &CssStylesheet, out: &mut BTreeSet<String>) {
  collect_defined_vars_in_nodes(&sheet.items, out);
}

/// Verify that every `var(--*)` reference resolves to a custom property defined in `all_defined`.
pub(super) fn check_var_parity(
  path: &RepoPath,
  source: &str,
  references: &[(String, ByteSpan)],
  all_defined: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  for (name, span) in references {
    if !all_defined.contains(name) {
      let line = line_number_at_offset(source, span.start());
      diagnostics.push(
        Diagnostic::error(
          path,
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
        for declaration in &rule.declarations {
          if declaration.name.starts_with("--") {
            out.insert(declaration.name.clone());
          }
        }
        collect_defined_vars_in_nodes(&rule.nested, out);
      }
      CssNode::AtRule(at_rule) => {
        if at_rule.name == "property" {
          for token in &at_rule.prelude {
            if let CssTokenKind::Identifier(identifier) = &token.kind
              && identifier.starts_with("--")
            {
              out.insert(identifier.clone());
            }
          }
        }
        for declaration in &at_rule.declarations {
          if declaration.name.starts_with("--") {
            out.insert(declaration.name.clone());
          }
        }
        collect_defined_vars_in_nodes(&at_rule.items, out);
      }
    }
  }
}

fn check_node_container(
  context: &mut CssRuleContext<'_>,
  items: &[CssNode],
  usage: &mut CssVarUsage,
) {
  let mut seen_selectors = BTreeSet::new();
  for item in items {
    match item {
      CssNode::Rule(rule) => {
        let normalized = normalize_selector(&rule.selector);
        if !normalized.is_empty() && !seen_selectors.insert(normalized.clone()) {
          context.push(
            rule.selector_span,
            "css-duplicate-selector",
            format!("Duplicate CSS selector `{normalized}` in the same rule block."),
          );
        }
        check_declarations(
          context,
          Some(rule.block_open_end),
          &rule.declarations,
          &rule.nested,
          usage,
        );
        check_node_container(context, &rule.nested, usage);
      }
      CssNode::AtRule(at_rule) => {
        if at_rule.name == "property" {
          for token in &at_rule.prelude {
            if let CssTokenKind::Identifier(identifier) = &token.kind
              && identifier.starts_with("--")
            {
              usage.defined.insert(identifier.clone());
            }
          }
        }
        check_declarations(
          context,
          at_rule.block_open_end,
          &at_rule.declarations,
          &at_rule.items,
          usage,
        );
        check_node_container(context, &at_rule.items, usage);
      }
    }
  }
}

struct RankedCssDeclaration<'a> {
  declaration: &'a CssDeclaration,
  rank: usize,
}

fn check_declarations(
  context: &mut CssRuleContext<'_>,
  block_open_end: Option<usize>,
  declarations: &[CssDeclaration],
  nested: &[CssNode],
  usage: &mut CssVarUsage,
) {
  let mut seen_properties = BTreeSet::new();
  let mut has_duplicate_or_unknown = false;
  let mut previous_recess: Option<(usize, &str)> = None;
  let mut ranked_declarations = Vec::new();
  let mut order_violations: Vec<(ByteSpan, String)> = Vec::new();

  for declaration in declarations {
    let is_custom = declaration.name.starts_with("--");
    let canonical =
      if is_custom { declaration.name.clone() } else { declaration.name.to_ascii_lowercase() };

    if is_custom {
      usage.defined.insert(declaration.name.clone());
    }
    if !seen_properties.insert(canonical.clone()) {
      has_duplicate_or_unknown = true;
      context.push(
        declaration.name_span,
        "css-duplicate-property",
        format!("Duplicate CSS property `{}` in declaration block.", declaration.name),
      );
    }
    if let Some(important_span) = declaration.important_span {
      context.push(
        important_span,
        "css-no-important",
        format!(
          "`!important` is forbidden on `{}`; resolve specificity cleanly.",
          declaration.name
        ),
      );
    }

    if !is_custom {
      if !is_known_css_property(&canonical) {
        has_duplicate_or_unknown = true;
        context.push(
          declaration.name_span,
          "css-unknown-property",
          format!("Unknown or disallowed CSS property `{}`.", declaration.name),
        );
      } else if let Some(rank) = recess_rank(&canonical) {
        if let Some((previous_rank, previous_name)) = previous_recess
          && rank < previous_rank
        {
          order_violations.push((
            declaration.name_span,
            format!(
              "CSS property `{}` should precede `{previous_name}` (Recess property order).",
              declaration.name
            ),
          ));
        } else {
          previous_recess = Some((rank, declaration.name.as_str()));
        }
        ranked_declarations.push(RankedCssDeclaration { declaration, rank });
      }
    }
    check_value_tokens(context, is_custom, &declaration.value_tokens, usage);
  }

  if order_violations.is_empty() {
    return;
  }

  let edits = if context.has_syntax_errors || has_duplicate_or_unknown {
    Vec::new()
  } else {
    build_css_recess_edits(context, block_open_end, declarations, nested, &ranked_declarations)
  };
  for (span, message) in order_violations {
    context.push_with_edits(span, "css-property-order", message, edits.clone());
  }
}

fn build_css_recess_edits(
  context: &CssRuleContext<'_>,
  block_open_end: Option<usize>,
  declarations: &[CssDeclaration],
  nested: &[CssNode],
  ranked: &[RankedCssDeclaration<'_>],
) -> Vec<TextEdit> {
  if ranked.len() < 2 {
    return Vec::new();
  }
  let mut order: Vec<usize> = (0..ranked.len()).collect();
  order.sort_by_key(|&i| ranked[i].rank);

  let line_bounds: Vec<(usize, usize)> = ranked
    .iter()
    .map(|entry| {
      let span = entry.declaration.declaration_span;
      let end_last = span.end().saturating_sub(1).max(span.start());
      (context.lines.line_at_offset(span.start()), context.lines.line_at_offset(end_last))
    })
    .collect();

  let line_distinct = are_css_declarations_line_distinct(context, ranked, &line_bounds);

  if !line_distinct {
    return permute_same_line_css_declarations(context.path, context.source, ranked, &order);
  }

  let block_start = block_open_end.unwrap_or(0);
  let block_end = declarations
    .iter()
    .map(|d| d.declaration_span.end())
    .chain(nested.iter().map(|n| n.span().end()))
    .max()
    .unwrap_or(block_start);
  let comment_spans = scan_css_comment_spans(context.source, block_start, block_end);
  let child_spans =
    build_expanded_css_child_spans(context, block_open_end, declarations, nested, &comment_spans);

  let mut slots = Vec::with_capacity(ranked.len());
  let mut unit_texts = Vec::with_capacity(ranked.len());
  let mut unit_line_ranges = Vec::with_capacity(ranked.len());

  for (k, entry) in ranked.iter().enumerate() {
    let (start_line, end_line) = line_bounds[k];
    let floor_line = compute_css_declaration_floor_line(
      &context.lines,
      block_open_end,
      &child_spans,
      entry.declaration.declaration_span.start(),
    );
    let unit_start_line = claim_spanned_comment_start_line(
      &context.lines,
      context.source,
      &comment_spans,
      start_line,
      floor_line,
    );
    if unit_start_line < floor_line {
      return Vec::new();
    }
    unit_line_ranges.push((unit_start_line, end_line));

    let slot_start = context.lines.line_start(unit_start_line);
    let slot_end = context.lines.line_content_end(context.source, end_line);
    slots.push(ByteSpan::new(slot_start, slot_end));

    let declaration_end = entry.declaration.declaration_span.end();
    let unit_text = if entry.declaration.has_semicolon {
      context.source[slot_start..slot_end].to_owned()
    } else {
      format!(
        "{};{}",
        &context.source[slot_start..declaration_end],
        &context.source[declaration_end..slot_end]
      )
    };
    unit_texts.push(unit_text);
  }

  if crosses_unattached_css_comment_barrier(
    &context.lines,
    &comment_spans,
    &child_spans,
    &unit_line_ranges,
    &order,
  ) {
    return Vec::new();
  }

  let sorted_texts: Vec<String> =
    order.iter().map(|&original| unit_texts[original].clone()).collect();
  permute_slots(context.path, context.source, &slots, &sorted_texts)
}

fn crosses_unattached_css_comment_barrier(
  lines: &LineIndex,
  comment_spans: &[ByteSpan],
  child_spans: &[ByteSpan],
  unit_line_ranges: &[(usize, usize)],
  order: &[usize],
) -> bool {
  (1..unit_line_ranges.len()).any(|k| {
    let previous_end_line = unit_line_ranges[k - 1].1;
    let next_start_line = unit_line_ranges[k].0;
    has_unattached_css_comment_in_gap(
      lines,
      comment_spans,
      child_spans,
      previous_end_line + 1,
      next_start_line.saturating_sub(1),
    ) && permutation_crosses_barrier(order, k - 1)
  })
}

fn are_css_declarations_line_distinct(
  context: &CssRuleContext<'_>,
  ranked: &[RankedCssDeclaration<'_>],
  line_bounds: &[(usize, usize)],
) -> bool {
  line_bounds.windows(2).all(|w| w[0].1 < w[1].0)
    && ranked.iter().zip(line_bounds).all(|(entry, &(start_line, end_line))| {
      let line_start = context.lines.line_start(start_line);
      let line_end = context.lines.line_content_end(context.source, end_line);
      let lead_ok = context.source[line_start..entry.declaration.declaration_span.start()]
        .bytes()
        .all(|b| b == b' ' || b == b'\t');
      let tail =
        context.source[entry.declaration.declaration_span.end().min(line_end)..line_end].trim();
      lead_ok && (tail.is_empty() || is_single_line_css_comment(tail))
    })
}

fn permute_same_line_css_declarations(
  path: &RepoPath,
  source: &str,
  ranked: &[RankedCssDeclaration<'_>],
  order: &[usize],
) -> Vec<TextEdit> {
  let first_start = ranked[0].declaration.declaration_span.start();
  let last_end = ranked[ranked.len() - 1].declaration.declaration_span.end();
  if source[first_start..last_end].contains("/*") {
    return Vec::new();
  }
  let slots: Vec<ByteSpan> = ranked.iter().map(|r| r.declaration.declaration_span).collect();
  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&original| {
      let span = ranked[original].declaration.declaration_span;
      let raw = &source[span.start()..span.end()];
      if ranked[original].declaration.has_semicolon { raw.to_owned() } else { format!("{raw};") }
    })
    .collect();
  permute_slots(path, source, &slots, &sorted_texts)
}

fn build_expanded_css_child_spans(
  context: &CssRuleContext<'_>,
  block_open_end: Option<usize>,
  declarations: &[CssDeclaration],
  nested: &[CssNode],
  comment_spans: &[ByteSpan],
) -> Vec<ByteSpan> {
  let mut raw: Vec<ByteSpan> = declarations.iter().map(|d| d.declaration_span).collect();
  raw.extend(nested.iter().map(CssNode::span));
  raw.sort_by_key(|span| span.start());

  let base_floor =
    block_open_end.map_or(1, |offset| context.lines.line_at_offset(offset.saturating_sub(1)) + 1);
  let mut expanded = Vec::with_capacity(raw.len());
  for (index, span) in raw.iter().copied().enumerate() {
    let child_floor = if index == 0 {
      base_floor
    } else {
      let previous = raw[index - 1];
      let previous_end_last = previous.end().saturating_sub(1).max(previous.start());
      base_floor.max(context.lines.line_at_offset(previous_end_last) + 1)
    };
    let start_line = context.lines.line_at_offset(span.start());
    let line_start = context.lines.line_start(start_line);
    let clean_lead =
      context.source[line_start..span.start()].bytes().all(|b| b == b' ' || b == b'\t');
    let claimed_line = if clean_lead {
      claim_spanned_comment_start_line(
        &context.lines,
        context.source,
        comment_spans,
        start_line,
        child_floor,
      )
    } else {
      start_line
    };
    let new_start =
      if claimed_line < start_line { context.lines.line_start(claimed_line) } else { span.start() };
    expanded.push(ByteSpan::new(new_start, span.end()));
  }
  expanded
}

fn compute_css_declaration_floor_line(
  lines: &LineIndex,
  block_open_end: Option<usize>,
  child_spans: &[ByteSpan],
  declaration_start: usize,
) -> usize {
  let mut floor =
    block_open_end.map_or(1, |offset| lines.line_at_offset(offset.saturating_sub(1)) + 1);
  for child in child_spans {
    if child.end() <= declaration_start {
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
    let comment_line = lines.line_at_offset(comment.start());
    if comment_line < gap_start_line || comment_line > gap_end_line {
      return false;
    }
    !child_spans.iter().any(|child| {
      let child_start = lines.line_at_offset(child.start());
      let child_end = lines.line_at_offset(child.end().saturating_sub(1).max(child.start()));
      comment_line >= child_start && comment_line <= child_end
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
  let mut index = start_bound.min(bytes.len());
  let limit = end_bound.min(bytes.len());
  let mut spans = Vec::new();
  while index < limit {
    let byte = bytes[index];
    if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
      let start = index;
      index += 2;
      while index + 1 < bytes.len() {
        if bytes[index] == b'*' && bytes[index + 1] == b'/' {
          index += 2;
          break;
        }
        index += 1;
      }
      spans.push(ByteSpan::new(start, index.min(bytes.len())));
    } else if byte == b'"' || byte == b'\'' {
      index += 1;
      while index < bytes.len() {
        if bytes[index] == b'\\' {
          index = (index + 2).min(bytes.len());
        } else if bytes[index] == byte {
          index += 1;
          break;
        } else {
          index += 1;
        }
      }
    } else {
      index += 1;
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
  context: &mut CssRuleContext<'_>,
  is_custom_property: bool,
  tokens: &[CssToken],
  usage: &mut CssVarUsage,
) {
  let mut frames: Vec<FnFrame> = Vec::new();
  let mut modern_color_commas: Vec<bool> = Vec::new();

  for token in tokens {
    record_var_ref(&mut frames, token, usage);
    let in_url = frames.contains(&FnFrame::Url);
    let in_math = frames.contains(&FnFrame::Math);

    match &token.kind {
      CssTokenKind::Function(raw_fn) => {
        frames.push(enter_function_frame(context, raw_fn, token.span, &mut modern_color_commas));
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
          context.push(
            token.span,
            "css-value-hygiene",
            "Legacy comma-separated `rgb()`/`hsl()` syntax is forbidden; use modern space-separated syntax."
              .to_owned(),
          );
        }
      }
      CssTokenKind::Dimension { number, unit } if !is_custom_property && !in_math && !in_url => {
        let unit_lower = unit.to_ascii_lowercase();
        if is_zero_numeric(number) && LENGTH_UNITS.binary_search(&unit_lower.as_str()).is_ok() {
          context.push(
            token.span,
            "css-value-hygiene",
            format!("Redundant length unit on zero value `{number}{unit}`; write unitless `0`."),
          );
        }
      }
      CssTokenKind::Hash(hex) if !in_url => check_hex_color(context, hex, token.span),
      _ => {}
    }
  }
}

fn record_var_ref(frames: &mut [FnFrame], token: &CssToken, usage: &mut CssVarUsage) {
  if let Some(FnFrame::Var { expecting_name }) = frames.last_mut()
    && *expecting_name
    && token.kind != CssTokenKind::Whitespace
  {
    *expecting_name = false;
    if let CssTokenKind::Identifier(identifier) = &token.kind
      && identifier.starts_with("--")
    {
      usage.references.push((identifier.clone(), token.span));
    }
  }
}

fn enter_function_frame(
  context: &mut CssRuleContext<'_>,
  raw_fn: &str,
  span: ByteSpan,
  modern_color_commas: &mut Vec<bool>,
) -> FnFrame {
  let lower = raw_fn.to_ascii_lowercase();
  if matches!(lower.as_str(), "rgba" | "hsla") {
    context.push(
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

fn check_hex_color(context: &mut CssRuleContext<'_>, hex: &str, span: ByteSpan) {
  if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
    return;
  }
  if !matches!(hex.len(), 3 | 4 | 6 | 8) {
    context.push(
      span,
      "css-value-hygiene",
      format!("Invalid hex color `#{hex}`; expected 3, 4, 6, or 8 hex digits."),
    );
    return;
  }
  if hex.bytes().any(|b| b.is_ascii_uppercase()) {
    context.push(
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
    context.push(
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
  for character in raw.trim().chars() {
    if character.is_ascii_whitespace() {
      pending_space = !out.is_empty();
      continue;
    }
    if character == ',' {
      out.push_str(", ");
      pending_space = false;
      continue;
    }
    if pending_space && !out.ends_with(", ") {
      out.push(' ');
    }
    pending_space = false;
    out.push(character);
  }
  out
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
