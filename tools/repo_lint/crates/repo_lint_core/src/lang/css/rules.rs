//! CSS rule verification: `!important`, duplicate properties/selectors, curated property
//! allowlist, modern unit/color hygiene, Recess property ordering, and `var(--*)` collection.
// cSpell:words cqmax cqmin hexdigit

use std::collections::BTreeSet;

use super::lexer::{CssToken, CssTokenKind};
use super::order::{is_known_css_property, recess_rank};
use super::parser::{CssDeclaration, CssNode, CssStylesheet};
use crate::config::line_number_at_offset;
use crate::diagnostics::{ByteSpan, Diagnostic};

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
  rel: &'a str,
  source: &'a str,
  diags: &'a mut Vec<Diagnostic>,
}

impl CssRuleCtx<'_> {
  fn push(&mut self, span: ByteSpan, rule: &str, message: String) {
    let line = line_number_at_offset(self.source, span.start());
    self.diags.push(Diagnostic::error(self.rel, line, rule, message).with_span(span));
  }
}

/// Analyze a parsed CSS stylesheet, pushing single-file diagnostics and returning `var(--*)` usage.
#[must_use]
pub(super) fn analyze_stylesheet(
  rel: &str,
  source: &str,
  sheet: &CssStylesheet,
  diags: &mut Vec<Diagnostic>,
) -> CssVarUsage {
  let mut ctx = CssRuleCtx { rel, source, diags };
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
  rel: &str,
  source: &str,
  references: &[(String, ByteSpan)],
  all_defined: &BTreeSet<String>,
  diags: &mut Vec<Diagnostic>,
) {
  let mut ctx = CssRuleCtx { rel, source, diags };
  for (name, span) in references {
    if !all_defined.contains(name) {
      ctx.push(
        *span,
        "css-var-parity",
        format!("Undefined CSS custom property `{name}` referenced in `var(...)`."),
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
        check_declarations(ctx, &rule.declarations, usage);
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
        check_declarations(ctx, &at_rule.declarations, usage);
        check_node_container(ctx, &at_rule.items, usage);
      }
    }
  }
}

fn check_declarations(
  ctx: &mut CssRuleCtx<'_>,
  declarations: &[CssDeclaration],
  usage: &mut CssVarUsage,
) {
  let mut seen_props = BTreeSet::new();
  let mut prev_recess: Option<(usize, &str)> = None;

  for decl in declarations {
    let is_custom = decl.name.starts_with("--");
    let canonical = if is_custom { decl.name.clone() } else { decl.name.to_ascii_lowercase() };

    if is_custom {
      usage.defined.insert(decl.name.clone());
    }
    if !seen_props.insert(canonical.clone()) {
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
      check_standard_property(ctx, decl, &canonical, &mut prev_recess);
    }
    check_value_tokens(ctx, is_custom, &decl.value_tokens, usage);
  }
}

fn check_standard_property<'a>(
  ctx: &mut CssRuleCtx<'_>,
  decl: &'a CssDeclaration,
  canonical: &str,
  prev_recess: &mut Option<(usize, &'a str)>,
) {
  if !is_known_css_property(canonical) {
    ctx.push(
      decl.name_span,
      "css-unknown-property",
      format!("Unknown or disallowed CSS property `{}`.", decl.name),
    );
    return;
  }
  let Some(rank) = recess_rank(canonical) else {
    return;
  };
  if let Some((prev_rank, prev_name)) = *prev_recess
    && rank < prev_rank
  {
    ctx.push(
      decl.name_span,
      "css-property-order",
      format!("CSS property `{}` should precede `{prev_name}` (Recess property order).", decl.name),
    );
  }
  *prev_recess = Some((rank, decl.name.as_str()));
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
