//! Strict-HTML rule verification with `ByteSpan` diagnostics.

use std::collections::BTreeSet;

use super::parser::{
  HtmlAttr,
  HtmlDocument,
  HtmlElement,
  QuoteStyle,
  RULE_HTML_DOCTYPE,
  RULE_HTML_SYNTAX_ERROR,
  RULE_HTML_TAG_BALANCE,
};
use crate::config::line_number_at_offset;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TextEdit};
use crate::rules::text_fix::permute_slots;

const ATTR_PRIORITY: &[&str] =
  &["class", "id", "name", "src", "for", "type", "rel", "href", "value", "title", "alt", "role"];

const UNLABELED_INPUT_TYPES: &[&str] = &["button", "hidden", "image", "reset", "submit"];

#[derive(Default)]
struct DocIndex {
  ids: BTreeSet<String>,
  label_targets: BTreeSet<String>,
  tab_targets: Vec<(String, ByteSpan)>,
  controls_needing_label: Vec<(String, String, ByteSpan)>,
  has_visible_main: bool,
}

struct HtmlRuleCtx<'a> {
  rel: &'a RepoPath,
  source: &'a str,
  syntax_error_spans: Vec<ByteSpan>,
  diags: &'a mut Vec<Diagnostic>,
}

impl HtmlRuleCtx<'_> {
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

/// Run all strict-HTML rules over a parsed document.
pub(super) fn analyze_html(
  rel: &RepoPath,
  source: &str,
  doc: &HtmlDocument,
  diags: &mut Vec<Diagnostic>,
) {
  let syntax_error_spans =
    doc.errors.iter().filter(|e| e.rule == RULE_HTML_SYNTAX_ERROR).map(|e| e.span).collect();
  let mut ctx = HtmlRuleCtx { rel, source, syntax_error_spans, diags };
  for err in &doc.errors {
    ctx.push(err.span, err.rule, err.message.clone());
  }

  check_doctype_and_skeleton(&mut ctx, doc);

  let mut index = DocIndex::default();
  for root in &doc.roots {
    walk_element(&mut ctx, root, false, &mut index);
  }

  if !index.has_visible_main {
    let span = doc.roots.first().map_or_else(|| ByteSpan::new(0, 0), |el| el.tag_span);
    ctx.push(
      span,
      "html-require-main",
      "HTML document must contain at least one visible `<main>` landmark element.".to_owned(),
    );
  }

  for (tag, control_id, span) in &index.controls_needing_label {
    if !index.label_targets.contains(control_id) {
      ctx.push(
        *span,
        "html-a11y",
        format!(
          "`<{tag} id=\"{control_id}\">` requires a matching `<label for=\"{control_id}\">`, wrapping `<label>`, or `aria-label`/`aria-labelledby`."
        ),
      );
    }
  }

  for (target_raw, span) in &index.tab_targets {
    let Some(target_id) = target_raw.strip_prefix('#') else {
      ctx.push(
        *span,
        "html-tab-target-parity",
        format!(
          "`data-tab-target=\"{target_raw}\"` must start with `#` and reference an element `id`."
        ),
      );
      continue;
    };
    if target_id.is_empty() || !index.ids.contains(target_id) {
      ctx.push(
        *span,
        "html-tab-target-parity",
        format!("`data-tab-target=\"{target_raw}\"` does not match any `id=\"{target_id}\"` element in this document."),
      );
    }
  }
}

fn check_doctype_and_skeleton(ctx: &mut HtmlRuleCtx<'_>, doc: &HtmlDocument) {
  match &doc.doctype {
    None => ctx.push(
      ByteSpan::new(0, 0),
      RULE_HTML_DOCTYPE,
      "HTML document must start with lowercase `<!doctype html>`.".to_owned(),
    ),
    Some(doctype) => {
      if doc.doctype_preceded_by_content {
        ctx.push(
          doctype.span,
          RULE_HTML_DOCTYPE,
          "`<!doctype html>` must appear before any HTML content.".to_owned(),
        );
      }
      if doctype.raw != "<!doctype html>" {
        ctx.push(
          doctype.span,
          RULE_HTML_DOCTYPE,
          format!("Doctype `{}` must be exact lowercase `<!doctype html>`.", doctype.raw),
        );
      }
    }
  }

  let Some(html_el) = doc.roots.iter().find(|el| el.tag == "html") else {
    let span = doc.roots.first().map_or_else(|| ByteSpan::new(0, 0), |el| el.tag_span);
    ctx.push(
      span,
      RULE_HTML_DOCTYPE,
      "HTML document must contain an `<html lang=\"...\">` root element.".to_owned(),
    );
    return;
  };
  let has_lang = attr_value(html_el, "lang").is_some_and(|val| !val.trim().is_empty());
  if !has_lang {
    ctx.push(
      html_el.tag_span,
      RULE_HTML_DOCTYPE,
      "`<html>` element must specify a non-empty `lang` attribute.".to_owned(),
    );
  }
  let head_el = html_el.children.iter().find(|el| el.tag == "head");
  if let Some(head) = head_el {
    let has_title = head
      .children
      .iter()
      .find(|el| el.tag == "title")
      .is_some_and(|t| !t.text_content.trim().is_empty());
    if !has_title {
      ctx.push(
        head.tag_span,
        RULE_HTML_DOCTYPE,
        "`<head>` must contain a non-empty `<title>` element.".to_owned(),
      );
    }
  } else {
    ctx.push(
      html_el.tag_span,
      RULE_HTML_DOCTYPE,
      "`<html>` must contain a `<head>` element.".to_owned(),
    );
  }
  if !html_el.children.iter().any(|el| el.tag == "body") {
    ctx.push(
      html_el.tag_span,
      RULE_HTML_DOCTYPE,
      "`<html>` must contain a `<body>` element.".to_owned(),
    );
  }
}

fn walk_element(
  ctx: &mut HtmlRuleCtx<'_>,
  el: &HtmlElement,
  inside_label: bool,
  index: &mut DocIndex,
) {
  if el.tag == "main" && !has_attr(el, "hidden") {
    index.has_visible_main = true;
  }

  check_attributes(ctx, el, index);
  check_inline_script_and_sri(ctx, el);
  check_a11y_element(ctx, el, inside_label, index);

  if el.tag == "label"
    && let Some(target_for) = attr_value(el, "for")
    && !target_for.trim().is_empty()
  {
    index.label_targets.insert(target_for.trim().to_owned());
  }

  let next_inside_label = inside_label || el.tag == "label";
  for child in &el.children {
    walk_element(ctx, child, next_inside_label, index);
  }
}

fn check_attributes(ctx: &mut HtmlRuleCtx<'_>, el: &HtmlElement, index: &mut DocIndex) {
  let mut seen_names = BTreeSet::new();
  let mut has_duplicate_attr = false;
  let mut has_unquoted_attr = false;
  let mut prev_sort_key: Option<(usize, String)> = None;
  let mut first_order_violation: Option<(ByteSpan, String)> = None;

  for attr in &el.attrs {
    let lower = attr.name.to_ascii_lowercase();
    if !el.in_svg && attr.name.bytes().any(|b| b.is_ascii_uppercase()) {
      ctx.push(
        attr.name_span,
        RULE_HTML_TAG_BALANCE,
        format!("HTML attribute `{}` must be lowercase (`{lower}`).", attr.name),
      );
    }
    if !seen_names.insert(lower.clone()) {
      has_duplicate_attr = true;
      ctx.push(
        attr.name_span,
        "html-duplicate-attr",
        format!("Duplicate HTML attribute `{lower}` on `<{}>`.", el.tag),
      );
    }
    if let Some(val) = &attr.value
      && val.quote != QuoteStyle::Double
    {
      if val.quote == QuoteStyle::Unquoted {
        has_unquoted_attr = true;
      }
      ctx.push(
        val.span,
        "html-attr-quotes",
        format!("HTML attribute `{lower}` must use double quotes (`\"...\"`)."),
      );
    }

    let current_key = attr_sort_key(&lower);
    if let Some(prev) = &prev_sort_key
      && current_key < *prev
    {
      if first_order_violation.is_none() {
        first_order_violation = Some((
          attr.name_span,
          format!(
            "Attributes on `<{}>` must be sorted: `{lower}` should precede `{}`.",
            el.tag, prev.1
          ),
        ));
      }
    } else {
      prev_sort_key = Some(current_key);
    }

    check_special_attribute(ctx, el, attr, &lower, index);
  }

  if let Some((span, message)) = first_order_violation {
    let edits = if has_duplicate_attr
      || has_unquoted_attr
      || attrs_overlap_syntax_error(&el.attrs, &ctx.syntax_error_spans)
    {
      Vec::new()
    } else {
      build_html_attr_sort_edits(ctx.rel, ctx.source, &el.attrs)
    };
    ctx.push_with_edits(span, "html-attr-sorted", message, edits);
  }
}

fn attrs_overlap_syntax_error(attrs: &[HtmlAttr], syntax_errors: &[ByteSpan]) -> bool {
  let (Some(first), Some(last)) = (attrs.first(), attrs.last()) else {
    return false;
  };
  let start = first.span.start();
  let end = last.span.end();
  syntax_errors.iter().any(|err| err.start() < end && err.end() >= start)
}

struct SortedHtmlAttr {
  key: (usize, String),
  raw: String,
}

fn build_html_attr_sort_edits(rel: &RepoPath, source: &str, attrs: &[HtmlAttr]) -> Vec<TextEdit> {
  let slots: Vec<ByteSpan> = attrs.iter().map(|attr| attr.span).collect();
  let mut entries: Vec<SortedHtmlAttr> = attrs
    .iter()
    .map(|attr| {
      let lower = attr.name.to_ascii_lowercase();
      SortedHtmlAttr {
        key: attr_sort_key(&lower),
        raw: source[attr.span.start()..attr.span.end()].to_owned(),
      }
    })
    .collect();
  entries.sort_by(|a, b| a.key.cmp(&b.key));
  let sorted_texts: Vec<String> = entries.into_iter().map(|entry| entry.raw).collect();
  permute_slots(rel, source, &slots, &sorted_texts)
}

fn check_special_attribute(
  ctx: &mut HtmlRuleCtx<'_>,
  el: &HtmlElement,
  attr: &HtmlAttr,
  lower: &str,
  index: &mut DocIndex,
) {
  if lower.starts_with("on") && lower.len() > 2 {
    ctx.push(
      attr.name_span,
      "html-no-inline-script",
      format!("Inline event handler attribute `{lower}` is forbidden under strict CSP."),
    );
  } else if lower == "style" {
    ctx.push(
      attr.name_span,
      "html-no-inline-style",
      "Inline `style` attribute is forbidden under strict CSP; use CSS classes.".to_owned(),
    );
  } else if lower == "id" {
    check_id_attr(ctx, attr, index);
  } else if lower == "class" {
    check_class_attr(ctx, el, attr);
  } else if lower == "data-tab-target" {
    let raw = attr.value.as_ref().map_or("", |val| val.text.trim());
    index.tab_targets.push((raw.to_owned(), attr.span));
  }
}

fn check_id_attr(ctx: &mut HtmlRuleCtx<'_>, attr: &HtmlAttr, index: &mut DocIndex) {
  let Some(val) = &attr.value else {
    ctx.push(
      attr.span,
      "html-kebab-case",
      "`id` attribute must have a non-empty `kebab-case` value.".to_owned(),
    );
    return;
  };
  let id_val = val.text.trim();
  if !is_kebab_case(id_val) {
    ctx.push(val.span, "html-kebab-case", format!("HTML `id=\"{id_val}\"` must be `kebab-case`."));
  }
  if !id_val.is_empty() && !index.ids.insert(id_val.to_owned()) {
    ctx.push(
      val.span,
      "html-duplicate-id",
      format!("Duplicate HTML `id=\"{id_val}\"` in document."),
    );
  }
}

fn check_class_attr(ctx: &mut HtmlRuleCtx<'_>, el: &HtmlElement, attr: &HtmlAttr) {
  let Some(val) = &attr.value else {
    return;
  };
  let mut seen = BTreeSet::new();
  for token in val.text.split_ascii_whitespace() {
    if !is_kebab_case(token) {
      ctx.push(
        val.span,
        "html-kebab-case",
        format!("HTML class `{token}` on `<{}>` must be `kebab-case`.", el.tag),
      );
    }
    if !seen.insert(token) {
      ctx.push(
        val.span,
        "html-kebab-case",
        format!("Duplicate HTML class `{token}` on `<{}>`.", el.tag),
      );
    }
  }
}

fn check_inline_script_and_sri(ctx: &mut HtmlRuleCtx<'_>, el: &HtmlElement) {
  if el.tag == "style" {
    ctx.push(
      el.tag_span,
      "html-no-inline-script",
      "Inline `<style>` element is forbidden under strict CSP; use an external stylesheet."
        .to_owned(),
    );
    return;
  }
  if el.tag == "script" {
    let has_src = attr_value(el, "src").is_some_and(|v| !v.trim().is_empty());
    if !has_src {
      ctx.push(
        el.tag_span,
        "html-no-inline-script",
        "Inline `<script>` without a non-empty `src` attribute is forbidden under strict CSP."
          .to_owned(),
      );
    }
    if !el.text_content.trim().is_empty() {
      ctx.push(
        el.tag_span,
        "html-no-inline-script",
        "Inline `<script>` body is forbidden under strict CSP; move logic to an external module."
          .to_owned(),
      );
    }
  }

  if matches!(el.tag.as_str(), "script" | "link") {
    let url = if el.tag == "script" { attr_value(el, "src") } else { attr_value(el, "href") };
    let needs_sri = has_attr(el, "crossorigin") || url.is_some_and(is_external_url);
    let has_integrity = attr_value(el, "integrity").is_some_and(|v| !v.trim().is_empty());
    if needs_sri && !has_integrity {
      ctx.push(
        el.tag_span,
        "html-require-sri",
        format!(
          "External or `crossorigin` `<{}>` must include a non-empty `integrity` attribute.",
          el.tag
        ),
      );
    }
  }
}

fn check_a11y_element(
  ctx: &mut HtmlRuleCtx<'_>,
  el: &HtmlElement,
  inside_label: bool,
  index: &mut DocIndex,
) {
  if el.tag == "button" {
    let valid_type = attr_value(el, "type").is_some_and(|v| {
      matches!(v.trim().to_ascii_lowercase().as_str(), "button" | "submit" | "reset")
    });
    if !valid_type {
      ctx.push(
        el.tag_span,
        "html-a11y",
        "`<button>` must declare an explicit `type` (`button`, `submit`, or `reset`).".to_owned(),
      );
    }
    return;
  }

  if !matches!(el.tag.as_str(), "input" | "select" | "textarea") {
    return;
  }
  if el.tag == "input" {
    let input_type = attr_value(el, "type").map_or("text", str::trim).to_ascii_lowercase();
    if UNLABELED_INPUT_TYPES.binary_search(&input_type.as_str()).is_ok() {
      return;
    }
  }
  let has_aria_label = attr_value(el, "aria-label").is_some_and(|v| !v.trim().is_empty())
    || attr_value(el, "aria-labelledby").is_some_and(|v| !v.trim().is_empty());
  if inside_label || has_aria_label {
    return;
  }
  if let Some(id_val) = attr_value(el, "id").map(str::trim).filter(|s| !s.is_empty()) {
    index.controls_needing_label.push((el.tag.clone(), id_val.to_owned(), el.tag_span));
  } else {
    ctx.push(
      el.tag_span,
      "html-a11y",
      format!(
        "`<{}>` requires an associated `<label>`, `aria-label`, or `aria-labelledby`.",
        el.tag
      ),
    );
  }
}

fn attr_sort_key(lower: &str) -> (usize, String) {
  let rank = ATTR_PRIORITY.iter().position(|&item| item == lower).unwrap_or(ATTR_PRIORITY.len());
  (rank, lower.to_owned())
}

fn has_attr(el: &HtmlElement, name_lower: &str) -> bool {
  el.attrs.iter().any(|attr| attr.name.eq_ignore_ascii_case(name_lower))
}

fn attr_value<'a>(el: &'a HtmlElement, name_lower: &str) -> Option<&'a str> {
  el.attrs
    .iter()
    .find(|attr| attr.name.eq_ignore_ascii_case(name_lower))
    .and_then(|attr| attr.value.as_ref())
    .map(|val| val.text.as_str())
}

fn is_external_url(raw: &str) -> bool {
  let trimmed = raw.trim().to_ascii_lowercase();
  trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.starts_with("//")
}

fn is_kebab_case(token: &str) -> bool {
  let bytes = token.as_bytes();
  let Some(&first) = bytes.first() else {
    return false;
  };
  if !first.is_ascii_lowercase() {
    return false;
  }
  let mut prev_hyphen = false;
  for &b in &bytes[1..] {
    if b == b'-' {
      if prev_hyphen {
        return false;
      }
      prev_hyphen = true;
    } else if b.is_ascii_lowercase() || b.is_ascii_digit() {
      prev_hyphen = false;
    } else {
      return false;
    }
  }
  !prev_hyphen
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
