//! `ts-no-inline-style-attribute` and `ts-safe-url-sink` CSP & URL sink isolation gates.

use oxc_ast::ast::{
  Argument,
  AssignmentExpression,
  AssignmentTarget,
  CallExpression,
  Expression,
  MemberExpression,
  Program,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use super::queries::{
  as_call_expression,
  as_member_expression,
  member_property_name,
  static_string_expression,
  ts_diagnostic,
  unwrap_chain_identifier,
};
use crate::diagnostics::{Diagnostic, RepoPath};

const STYLE_RULE: &str = "ts-no-inline-style-attribute";
const URL_RULE: &str = "ts-safe-url-sink";

const DEFAULT_VALIDATORS: &[&str] = &["validateSafeUrl", "toSafeUrl"];
const URL_PROPERTIES: &[&str] = &["action", "formAction", "href", "src", "xlinkHref"];
const URL_ATTRIBUTES: &[&str] = &["action", "formaction", "href", "src", "xlink:href"];
const GLOBAL_RECEIVERS: &[&str] = &["document", "globalThis", "self", "window"];
const OPEN_RECEIVERS: &[&str] = &["globalThis", "self", "window"];
const SAFE_LITERAL_SCHEMES: &[&str] = &["https://", "http://", "blob:", "#", "./", "../"];

/// Run `ts-no-inline-style-attribute` and `ts-safe-url-sink` across `program`.
pub(super) fn check(
  path: &RepoPath,
  source: &str,
  program: &Program<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut visitor = DomAndUrlVisitor { path, source, diagnostics };
  visitor.visit_program(program);
}

struct DomAndUrlVisitor<'a> {
  path: &'a RepoPath,
  source: &'a str,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for DomAndUrlVisitor<'_> {
  fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
    self.check_style_assignment(it);
    self.check_url_assignment(it);
    walk::walk_assignment_expression(self, it);
  }

  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    self.check_style_call(it);
    self.check_url_call(it);
    walk::walk_call_expression(self, it);
  }
}

impl DomAndUrlVisitor<'_> {
  fn check_style_assignment(&mut self, assign: &AssignmentExpression<'_>) {
    if is_style_css_text_target(&assign.left) {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        assign.span,
        STYLE_RULE,
        "Assigning raw inline CSS via 'style.cssText' is forbidden under strict CSP (style-src 'self'); assign individual CSSOM element.style properties or CSS classes instead.".to_owned(),
      ));
    }
  }

  fn check_style_call(&mut self, call: &CallExpression<'_>) {
    let Some(method) = as_member_expression(&call.callee).and_then(member_property_name) else {
      return;
    };
    let attribute_arg = match method {
      "setAttribute" => call.arguments.first(),
      "setAttributeNS" => call.arguments.get(1),
      _ => None,
    };
    if let Some(arg) = attribute_arg
      && let Some(expression) = arg.as_expression()
      && static_string_expression(expression).is_some_and(|s| s.eq_ignore_ascii_case("style"))
    {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        call.span,
        STYLE_RULE,
        "Setting the inline 'style' attribute via setAttribute/setAttributeNS is blocked by strict CSP (style-src 'self'); use CSSOM element.style properties or CSS classes instead.".to_owned(),
      ));
    }
  }

  fn check_url_assignment(&mut self, assign: &AssignmentExpression<'_>) {
    match &assign.left {
      AssignmentTarget::AssignmentTargetIdentifier(identifier) if identifier.name == "location" => {
        self.report_if_unsafe_url(assign.right.span(), Some(&assign.right), "location");
      }
      _ => {
        let Some(member) = assign.left.as_member_expression() else {
          return;
        };
        let Some(property) = member_property_name(member) else {
          return;
        };
        if property.eq_ignore_ascii_case("srcdoc") {
          self.diagnostics.push(ts_diagnostic(
            self.path,
            self.source,
            assign.span,
            URL_RULE,
            "Assigning to 'srcdoc' is forbidden under strict HTML/CSP sink isolation.".to_owned(),
          ));
          return;
        }
        if property == "location" && is_global_receiver(member.object()) {
          self.report_if_unsafe_url(assign.right.span(), Some(&assign.right), "location");
          return;
        }
        if URL_PROPERTIES.binary_search(&property).is_ok() {
          self.report_if_unsafe_url(
            assign.right.span(),
            Some(&assign.right),
            &format!(".{property}"),
          );
        }
      }
    }
  }

  fn check_url_call(&mut self, call: &CallExpression<'_>) {
    if unwrap_chain_identifier(&call.callee) == Some("open") {
      if let Some(arg0) = call.arguments.first() {
        self.report_if_unsafe_url_arg(call.span, Some(arg0), "open()");
      }
      return;
    }
    let Some(callee_member) = as_member_expression(&call.callee) else {
      return;
    };
    let Some(method) = member_property_name(callee_member) else {
      return;
    };
    match method {
      "open" => {
        if is_open_receiver(callee_member.object())
          && let Some(arg0) = call.arguments.first()
        {
          self.report_if_unsafe_url_arg(call.span, Some(arg0), "open()");
        }
      }
      "assign" | "replace" => {
        if is_location_object(callee_member.object()) {
          self.report_if_unsafe_url_arg(
            call.span,
            call.arguments.first(),
            &format!("location.{method}()"),
          );
        }
      }
      "setAttribute" | "setAttributeNS" => {
        let (attribute_arg, value_arg) = if method == "setAttribute" {
          (call.arguments.first(), call.arguments.get(1))
        } else {
          (call.arguments.get(1), call.arguments.get(2))
        };
        let Some(attribute_name) =
          attribute_arg.and_then(Argument::as_expression).and_then(static_string_expression)
        else {
          return;
        };
        let lower = attribute_name.to_ascii_lowercase();
        if lower == "srcdoc" {
          self.diagnostics.push(ts_diagnostic(
            self.path,
            self.source,
            call.span,
            URL_RULE,
            format!(
              "Setting 'srcdoc' via {method}() is forbidden under strict HTML/CSP sink isolation."
            ),
          ));
        } else if URL_ATTRIBUTES.binary_search(&lower.as_str()).is_ok() {
          self.report_if_unsafe_url_arg(call.span, value_arg, &format!("{method}('{lower}')"));
        }
      }
      _ => {}
    }
  }

  fn report_if_unsafe_url_arg(
    &mut self,
    sink_span: Span,
    value_arg: Option<&Argument<'_>>,
    sink_label: &str,
  ) {
    let highlight = value_arg.map_or(sink_span, GetSpan::span);
    self.report_if_unsafe_url(highlight, value_arg.and_then(Argument::as_expression), sink_label);
  }

  fn report_if_unsafe_url(
    &mut self,
    highlight: Span,
    value_expression: Option<&Expression<'_>>,
    sink_label: &str,
  ) {
    if value_expression.is_some_and(is_allowed_url_expression) {
      return;
    }
    self.diagnostics.push(ts_diagnostic(
      self.path,
      self.source,
      highlight,
      URL_RULE,
      format!(
        "URL passed to '{sink_label}' must be an allowlisted static 'http:'/'https:'/'blob:'/relative literal, 'URL.createObjectURL(...)', or an allowlisted URL validator call."
      ),
    ));
  }
}

fn is_style_css_text_target(left: &AssignmentTarget<'_>) -> bool {
  let Some(member) = left.as_member_expression() else {
    return false;
  };
  if member_property_name(member) != Some("cssText") {
    return false;
  }
  as_member_expression(member.object())
    .and_then(member_property_name)
    .is_some_and(|property| property == "style")
}

fn is_allowed_url_expression(expression: &Expression<'_>) -> bool {
  if let Some(static_text) = static_string_expression(expression) {
    return is_safe_static_url(static_text);
  }
  let Some(call) = as_call_expression(expression) else {
    return false;
  };
  if let Some(name) = unwrap_chain_identifier(&call.callee) {
    return DEFAULT_VALIDATORS.contains(&name);
  }
  as_member_expression(&call.callee).is_some_and(is_create_object_url_call)
}

fn is_safe_static_url(raw: &str) -> bool {
  let trimmed = raw.trim();
  if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/\\") {
    return false;
  }
  trimmed.starts_with('/') || SAFE_LITERAL_SCHEMES.iter().any(|prefix| trimmed.starts_with(prefix))
}

fn is_create_object_url_call(callee: &MemberExpression<'_>) -> bool {
  if member_property_name(callee) != Some("createObjectURL") {
    return false;
  }
  if unwrap_chain_identifier(callee.object()) == Some("URL") {
    return true;
  }
  as_member_expression(callee.object())
    .is_some_and(|m| is_open_receiver(m.object()) && member_property_name(m) == Some("URL"))
}

fn is_location_object(expression: &Expression<'_>) -> bool {
  if unwrap_chain_identifier(expression) == Some("location") {
    return true;
  }
  as_member_expression(expression)
    .is_some_and(|m| member_property_name(m) == Some("location") && is_global_receiver(m.object()))
}

fn is_global_receiver(expression: &Expression<'_>) -> bool {
  unwrap_chain_identifier(expression)
    .is_some_and(|name| GLOBAL_RECEIVERS.binary_search(&name).is_ok())
}

fn is_open_receiver(expression: &Expression<'_>) -> bool {
  unwrap_chain_identifier(expression)
    .is_some_and(|name| OPEN_RECEIVERS.binary_search(&name).is_ok())
}

#[cfg(test)]
#[path = "dom_and_url_test.rs"]
mod tests;
