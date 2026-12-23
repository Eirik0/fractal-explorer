//! Strict-HTML rule verification with `ByteSpan` diagnostics.

use std::collections::BTreeSet;

use super::parser::{
  HtmlAttribute,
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

const ATTRIBUTE_PRIORITY: &[&str] =
  &["class", "id", "name", "src", "for", "type", "rel", "href", "value", "title", "alt", "role"];

const UNLABELED_INPUT_TYPES: &[&str] = &["button", "hidden", "image", "reset", "submit"];

#[derive(Default)]
struct DocumentIndex {
  ids: BTreeSet<String>,
  label_targets: BTreeSet<String>,
  tab_targets: Vec<(String, ByteSpan)>,
  controls_needing_label: Vec<(String, String, ByteSpan)>,
  has_visible_main: bool,
}

struct HtmlRuleContext<'a> {
  path: &'a RepoPath,
  source: &'a str,
  syntax_error_spans: Vec<ByteSpan>,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl HtmlRuleContext<'_> {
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

/// Run all strict-HTML rules over a parsed document.
pub(super) fn analyze_html(
  path: &RepoPath,
  source: &str,
  document: &HtmlDocument,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let syntax_error_spans =
    document.errors.iter().filter(|e| e.rule == RULE_HTML_SYNTAX_ERROR).map(|e| e.span).collect();
  let mut context = HtmlRuleContext { path, source, syntax_error_spans, diagnostics };
  for error in &document.errors {
    context.push(error.span, error.rule, error.message.clone());
  }

  check_doctype_and_skeleton(&mut context, document);

  let mut index = DocumentIndex::default();
  for root in &document.roots {
    walk_element(&mut context, root, false, &mut index);
  }

  if !index.has_visible_main {
    let span =
      document.roots.first().map_or_else(|| ByteSpan::new(0, 0), |element| element.tag_span);
    context.push(
      span,
      "html-require-main",
      "HTML document must contain at least one visible `<main>` landmark element.".to_owned(),
    );
  }

  for (tag, control_id, span) in &index.controls_needing_label {
    if !index.label_targets.contains(control_id) {
      context.push(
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
      context.push(
        *span,
        "html-tab-target-parity",
        format!(
          "`data-tab-target=\"{target_raw}\"` must start with `#` and reference an element `id`."
        ),
      );
      continue;
    };
    if target_id.is_empty() || !index.ids.contains(target_id) {
      context.push(
        *span,
        "html-tab-target-parity",
        format!("`data-tab-target=\"{target_raw}\"` does not match any `id=\"{target_id}\"` element in this document."),
      );
    }
  }
}

fn check_doctype_and_skeleton(context: &mut HtmlRuleContext<'_>, document: &HtmlDocument) {
  match &document.doctype {
    None => context.push(
      ByteSpan::new(0, 0),
      RULE_HTML_DOCTYPE,
      "HTML document must start with lowercase `<!doctype html>`.".to_owned(),
    ),
    Some(doctype) => {
      if document.doctype_preceded_by_content {
        context.push(
          doctype.span,
          RULE_HTML_DOCTYPE,
          "`<!doctype html>` must appear before any HTML content.".to_owned(),
        );
      }
      if doctype.raw != "<!doctype html>" {
        context.push(
          doctype.span,
          RULE_HTML_DOCTYPE,
          format!("Doctype `{}` must be exact lowercase `<!doctype html>`.", doctype.raw),
        );
      }
    }
  }

  let Some(html_element) = document.roots.iter().find(|element| element.tag == "html") else {
    let span =
      document.roots.first().map_or_else(|| ByteSpan::new(0, 0), |element| element.tag_span);
    context.push(
      span,
      RULE_HTML_DOCTYPE,
      "HTML document must contain an `<html lang=\"...\">` root element.".to_owned(),
    );
    return;
  };
  let has_lang =
    attribute_value(html_element, "lang").is_some_and(|value| !value.trim().is_empty());
  if !has_lang {
    context.push(
      html_element.tag_span,
      RULE_HTML_DOCTYPE,
      "`<html>` element must specify a non-empty `lang` attribute.".to_owned(),
    );
  }
  let head_element = html_element.children.iter().find(|element| element.tag == "head");
  if let Some(head) = head_element {
    let has_title = head
      .children
      .iter()
      .find(|element| element.tag == "title")
      .is_some_and(|t| !t.text_content.trim().is_empty());
    if !has_title {
      context.push(
        head.tag_span,
        RULE_HTML_DOCTYPE,
        "`<head>` must contain a non-empty `<title>` element.".to_owned(),
      );
    }
  } else {
    context.push(
      html_element.tag_span,
      RULE_HTML_DOCTYPE,
      "`<html>` must contain a `<head>` element.".to_owned(),
    );
  }
  if !html_element.children.iter().any(|element| element.tag == "body") {
    context.push(
      html_element.tag_span,
      RULE_HTML_DOCTYPE,
      "`<html>` must contain a `<body>` element.".to_owned(),
    );
  }
}

fn walk_element(
  context: &mut HtmlRuleContext<'_>,
  element: &HtmlElement,
  inside_label: bool,
  index: &mut DocumentIndex,
) {
  if element.tag == "main" && !has_attribute(element, "hidden") {
    index.has_visible_main = true;
  }

  check_attributes(context, element, index);
  check_inline_script_and_sri(context, element);
  check_a11y_element(context, element, inside_label, index);

  if element.tag == "label"
    && let Some(target_for) = attribute_value(element, "for")
    && !target_for.trim().is_empty()
  {
    index.label_targets.insert(target_for.trim().to_owned());
  }

  let next_inside_label = inside_label || element.tag == "label";
  for child in &element.children {
    walk_element(context, child, next_inside_label, index);
  }
}

fn check_attributes(
  context: &mut HtmlRuleContext<'_>,
  element: &HtmlElement,
  index: &mut DocumentIndex,
) {
  let mut seen_names = BTreeSet::new();
  let mut has_duplicate_attribute = false;
  let mut has_unquoted_attribute = false;
  let mut previous_sort_key: Option<(usize, String)> = None;
  let mut first_order_violation: Option<(ByteSpan, String)> = None;

  for attribute in &element.attributes {
    let lower = attribute.name.to_ascii_lowercase();
    if !element.in_svg && attribute.name.bytes().any(|b| b.is_ascii_uppercase()) {
      context.push(
        attribute.name_span,
        RULE_HTML_TAG_BALANCE,
        format!("HTML attribute `{}` must be lowercase (`{lower}`).", attribute.name),
      );
    }
    if !seen_names.insert(lower.clone()) {
      has_duplicate_attribute = true;
      context.push(
        attribute.name_span,
        "html-duplicate-attr",
        format!("Duplicate HTML attribute `{lower}` on `<{}>`.", element.tag),
      );
    }
    if let Some(value) = &attribute.value
      && value.quote != QuoteStyle::Double
    {
      if value.quote == QuoteStyle::Unquoted {
        has_unquoted_attribute = true;
      }
      context.push(
        value.span,
        "html-attr-quotes",
        format!("HTML attribute `{lower}` must use double quotes (`\"...\"`)."),
      );
    }

    let current_key = attribute_sort_key(&lower);
    if let Some(previous) = &previous_sort_key
      && current_key < *previous
    {
      if first_order_violation.is_none() {
        first_order_violation = Some((
          attribute.name_span,
          format!(
            "Attributes on `<{}>` must be sorted: `{lower}` should precede `{}`.",
            element.tag, previous.1
          ),
        ));
      }
    } else {
      previous_sort_key = Some(current_key);
    }

    check_special_attribute(context, element, attribute, &lower, index);
  }

  if let Some((span, message)) = first_order_violation {
    let edits = if has_duplicate_attribute
      || has_unquoted_attribute
      || attributes_overlap_syntax_error(&element.attributes, &context.syntax_error_spans)
    {
      Vec::new()
    } else {
      build_html_attribute_sort_edits(context.path, context.source, &element.attributes)
    };
    context.push_with_edits(span, "html-attr-sorted", message, edits);
  }
}

fn attributes_overlap_syntax_error(
  attributes: &[HtmlAttribute],
  syntax_errors: &[ByteSpan],
) -> bool {
  let (Some(first), Some(last)) = (attributes.first(), attributes.last()) else {
    return false;
  };
  let start = first.span.start();
  let end = last.span.end();
  syntax_errors.iter().any(|error| error.start() < end && error.end() >= start)
}

struct SortedHtmlAttribute {
  key: (usize, String),
  raw: String,
}

fn build_html_attribute_sort_edits(
  path: &RepoPath,
  source: &str,
  attributes: &[HtmlAttribute],
) -> Vec<TextEdit> {
  let slots: Vec<ByteSpan> = attributes.iter().map(|attribute| attribute.span).collect();
  let mut entries: Vec<SortedHtmlAttribute> = attributes
    .iter()
    .map(|attribute| {
      let lower = attribute.name.to_ascii_lowercase();
      SortedHtmlAttribute {
        key: attribute_sort_key(&lower),
        raw: source[attribute.span.start()..attribute.span.end()].to_owned(),
      }
    })
    .collect();
  entries.sort_by(|a, b| a.key.cmp(&b.key));
  let sorted_texts: Vec<String> = entries.into_iter().map(|entry| entry.raw).collect();
  permute_slots(path, source, &slots, &sorted_texts)
}

fn check_special_attribute(
  context: &mut HtmlRuleContext<'_>,
  element: &HtmlElement,
  attribute: &HtmlAttribute,
  lower: &str,
  index: &mut DocumentIndex,
) {
  if lower.starts_with("on") && lower.len() > 2 {
    context.push(
      attribute.name_span,
      "html-no-inline-script",
      format!("Inline event handler attribute `{lower}` is forbidden under strict CSP."),
    );
  } else if lower == "style" {
    context.push(
      attribute.name_span,
      "html-no-inline-style",
      "Inline `style` attribute is forbidden under strict CSP; use CSS classes.".to_owned(),
    );
  } else if lower == "id" {
    check_id_attribute(context, attribute, index);
  } else if lower == "class" {
    check_class_attribute(context, element, attribute);
  } else if lower == "data-tab-target" {
    let raw = attribute.value.as_ref().map_or("", |value| value.text.trim());
    index.tab_targets.push((raw.to_owned(), attribute.span));
  }
}

fn check_id_attribute(
  context: &mut HtmlRuleContext<'_>,
  attribute: &HtmlAttribute,
  index: &mut DocumentIndex,
) {
  let Some(value) = &attribute.value else {
    context.push(
      attribute.span,
      "html-kebab-case",
      "`id` attribute must have a non-empty `kebab-case` value.".to_owned(),
    );
    return;
  };
  let id_value = value.text.trim();
  if !is_kebab_case(id_value) {
    context.push(
      value.span,
      "html-kebab-case",
      format!("HTML `id=\"{id_value}\"` must be `kebab-case`."),
    );
  }
  if !id_value.is_empty() && !index.ids.insert(id_value.to_owned()) {
    context.push(
      value.span,
      "html-duplicate-id",
      format!("Duplicate HTML `id=\"{id_value}\"` in document."),
    );
  }
}

fn check_class_attribute(
  context: &mut HtmlRuleContext<'_>,
  element: &HtmlElement,
  attribute: &HtmlAttribute,
) {
  let Some(value) = &attribute.value else {
    return;
  };
  let mut seen = BTreeSet::new();
  for token in value.text.split_ascii_whitespace() {
    if !is_kebab_case(token) {
      context.push(
        value.span,
        "html-kebab-case",
        format!("HTML class `{token}` on `<{}>` must be `kebab-case`.", element.tag),
      );
    }
    if !seen.insert(token) {
      context.push(
        value.span,
        "html-kebab-case",
        format!("Duplicate HTML class `{token}` on `<{}>`.", element.tag),
      );
    }
  }
}

fn check_inline_script_and_sri(context: &mut HtmlRuleContext<'_>, element: &HtmlElement) {
  if element.tag == "style" {
    context.push(
      element.tag_span,
      "html-no-inline-script",
      "Inline `<style>` element is forbidden under strict CSP; use an external stylesheet."
        .to_owned(),
    );
    return;
  }
  if element.tag == "script" {
    let has_source = attribute_value(element, "src").is_some_and(|v| !v.trim().is_empty());
    if !has_source {
      context.push(
        element.tag_span,
        "html-no-inline-script",
        "Inline `<script>` without a non-empty `src` attribute is forbidden under strict CSP."
          .to_owned(),
      );
    }
    if !element.text_content.trim().is_empty() {
      context.push(
        element.tag_span,
        "html-no-inline-script",
        "Inline `<script>` body is forbidden under strict CSP; move logic to an external module."
          .to_owned(),
      );
    }
  }

  if matches!(element.tag.as_str(), "script" | "link") {
    let url = if element.tag == "script" {
      attribute_value(element, "src")
    } else {
      attribute_value(element, "href")
    };
    let needs_sri = has_attribute(element, "crossorigin") || url.is_some_and(is_external_url);
    let has_integrity = attribute_value(element, "integrity").is_some_and(|v| !v.trim().is_empty());
    if needs_sri && !has_integrity {
      context.push(
        element.tag_span,
        "html-require-sri",
        format!(
          "External or `crossorigin` `<{}>` must include a non-empty `integrity` attribute.",
          element.tag
        ),
      );
    }
  }
}

fn check_a11y_element(
  context: &mut HtmlRuleContext<'_>,
  element: &HtmlElement,
  inside_label: bool,
  index: &mut DocumentIndex,
) {
  if element.tag == "button" {
    let valid_type = attribute_value(element, "type").is_some_and(|v| {
      matches!(v.trim().to_ascii_lowercase().as_str(), "button" | "submit" | "reset")
    });
    if !valid_type {
      context.push(
        element.tag_span,
        "html-a11y",
        "`<button>` must declare an explicit `type` (`button`, `submit`, or `reset`).".to_owned(),
      );
    }
    return;
  }

  if !matches!(element.tag.as_str(), "input" | "select" | "textarea") {
    return;
  }
  if element.tag == "input" {
    let input_type =
      attribute_value(element, "type").map_or("text", str::trim).to_ascii_lowercase();
    if UNLABELED_INPUT_TYPES.binary_search(&input_type.as_str()).is_ok() {
      return;
    }
  }
  let has_aria_label = attribute_value(element, "aria-label").is_some_and(|v| !v.trim().is_empty())
    || attribute_value(element, "aria-labelledby").is_some_and(|v| !v.trim().is_empty());
  if inside_label || has_aria_label {
    return;
  }
  if let Some(id_value) = attribute_value(element, "id").map(str::trim).filter(|s| !s.is_empty()) {
    index.controls_needing_label.push((element.tag.clone(), id_value.to_owned(), element.tag_span));
  } else {
    context.push(
      element.tag_span,
      "html-a11y",
      format!(
        "`<{}>` requires an associated `<label>`, `aria-label`, or `aria-labelledby`.",
        element.tag
      ),
    );
  }
}

fn attribute_sort_key(lower: &str) -> (usize, String) {
  let rank =
    ATTRIBUTE_PRIORITY.iter().position(|&item| item == lower).unwrap_or(ATTRIBUTE_PRIORITY.len());
  (rank, lower.to_owned())
}

fn has_attribute(element: &HtmlElement, name_lower: &str) -> bool {
  element.attributes.iter().any(|attribute| attribute.name.eq_ignore_ascii_case(name_lower))
}

fn attribute_value<'a>(element: &'a HtmlElement, name_lower: &str) -> Option<&'a str> {
  element
    .attributes
    .iter()
    .find(|attribute| attribute.name.eq_ignore_ascii_case(name_lower))
    .and_then(|attribute| attribute.value.as_ref())
    .map(|value| value.text.as_str())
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
  let mut previous_hyphen = false;
  for &b in &bytes[1..] {
    if b == b'-' {
      if previous_hyphen {
        return false;
      }
      previous_hyphen = true;
    } else if b.is_ascii_lowercase() || b.is_ascii_digit() {
      previous_hyphen = false;
    } else {
      return false;
    }
  }
  !previous_hyphen
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
