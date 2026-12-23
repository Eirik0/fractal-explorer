//! `ts-class-encapsulation`: enforce ES2022 `#private` slots, 4-band `PropertyDefinition`s above
//! `constructor()`, single-statement forwarder arrow fields, and zero `static` state.
//!
//! Class method-band ordering (`static` -> `constructor()` -> `public` -> `#private`) is owned
//! exclusively by `outline.rs` (`ts-constructor-first` / `ts-public-first`) to match Rust and
//! Python outline boundaries without duplicate diagnostics.

use oxc_ast::ast::{
  AccessorProperty,
  ArrowFunctionBody,
  ArrowFunctionExpression,
  ClassBody,
  ClassElement,
  Expression,
  FormalParameter,
  MethodDefinitionKind,
  Program,
  PropertyDefinition,
  PropertyKey,
  Statement,
  TSAccessibility,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::Span;

use super::queries::{
  as_call_expression,
  as_member_expression,
  property_key_name,
  ts_diagnostic,
  unwrap_type_expression,
};
use crate::diagnostics::{Diagnostic, RepoPath};

const RULE: &str = "ts-class-encapsulation";

const FIELD_BAND_PUBLIC_READONLY: i32 = 0;
const FIELD_BAND_PRIVATE_READONLY: i32 = 1;
const FIELD_BAND_PUBLIC_MUTABLE: i32 = 2;
const FIELD_BAND_PRIVATE_MUTABLE: i32 = 3;

struct ClassOrderState {
  max_field_band: i32,
  seen_method_or_constructor: bool,
}

struct ClassFieldSpec<'a> {
  label: String,
  target_span: Span,
  is_static: bool,
  is_readonly: bool,
  is_private: bool,
  value: Option<&'a Expression<'a>>,
}

/// Run `ts-class-encapsulation` across `program`.
pub(super) fn check(
  path: &RepoPath,
  source: &str,
  program: &Program<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut visitor = ClassEncapsulationVisitor { path, source, diagnostics };
  visitor.visit_program(program);
}

struct ClassEncapsulationVisitor<'a> {
  path: &'a RepoPath,
  source: &'a str,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for ClassEncapsulationVisitor<'_> {
  fn visit_class_body(&mut self, it: &ClassBody<'a>) {
    self.check_class_body(it);
    walk::walk_class_body(self, it);
  }

  fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
    if it.has_modifier() {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        it.span,
        RULE,
        "Constructor parameter properties are forbidden; declare explicit fields above constructor() using #private for internal state.".to_owned(),
      ));
    }
    walk::walk_formal_parameter(self, it);
  }
}

impl ClassEncapsulationVisitor<'_> {
  fn check_class_body(&mut self, body: &ClassBody<'_>) {
    let mut state = ClassOrderState { max_field_band: -1, seen_method_or_constructor: false };

    for element in &body.body {
      match element {
        ClassElement::StaticBlock(block) => {
          self.diagnostics.push(ts_diagnostic(
            self.path,
            self.source,
            block.span,
            RULE,
            "Class static {} initialization blocks are forbidden; initialize at module scope."
              .to_owned(),
          ));
        }
        ClassElement::PropertyDefinition(property) => {
          self.check_accessibility(property.accessibility, false, &property.key, property.span);
          if !property.r#type.is_abstract() {
            self.check_property_field(property, &mut state);
          }
        }
        ClassElement::AccessorProperty(accessor) => {
          self.check_accessibility(accessor.accessibility, false, &accessor.key, accessor.span);
          if !accessor.r#type.is_abstract() {
            self.check_accessor_field(accessor, &mut state);
          }
        }
        ClassElement::MethodDefinition(method) => {
          let is_ctor = method.kind == MethodDefinitionKind::Constructor;
          self.check_accessibility(method.accessibility, is_ctor, &method.key, method.span);
          if !method.r#type.is_abstract() {
            state.seen_method_or_constructor = true;
          }
        }
        ClassElement::TSIndexSignature(_) => {}
      }
    }
  }

  fn check_accessibility(
    &mut self,
    accessibility: Option<TSAccessibility>,
    is_constructor: bool,
    key: &PropertyKey<'_>,
    fallback_span: Span,
  ) {
    let Some(modifier) = accessibility else {
      return;
    };
    if !matches!(modifier, TSAccessibility::Private | TSAccessibility::Protected) {
      return;
    }
    if is_constructor && modifier == TSAccessibility::Private {
      return;
    }
    let modifier_name = if modifier == TSAccessibility::Private { "private" } else { "protected" };
    let (label, target_span) =
      property_key_name(key).unwrap_or_else(|| ("<member>".to_owned(), fallback_span));
    self.diagnostics.push(ts_diagnostic(
      self.path,
      self.source,
      target_span,
      RULE,
      format!(
        "TypeScript '{modifier_name}' modifier on '{label}' is forbidden; use native ES2022 '#private' fields and methods for runtime slot encapsulation."
      ),
    ));
  }

  fn check_property_field(
    &mut self,
    property: &PropertyDefinition<'_>,
    state: &mut ClassOrderState,
  ) {
    let (label, target_span) =
      property_key_name(&property.key).unwrap_or_else(|| ("<field>".to_owned(), property.span));
    let spec = ClassFieldSpec {
      label,
      target_span,
      is_static: property.r#static,
      is_readonly: property.readonly,
      is_private: is_private_field(&property.key, property.accessibility),
      value: property.value.as_ref(),
    };
    self.check_field(&spec, state);
  }

  fn check_accessor_field(&mut self, accessor: &AccessorProperty<'_>, state: &mut ClassOrderState) {
    let (label, target_span) =
      property_key_name(&accessor.key).unwrap_or_else(|| ("<field>".to_owned(), accessor.span));
    let spec = ClassFieldSpec {
      label,
      target_span,
      is_static: accessor.r#static,
      is_readonly: false,
      is_private: is_private_field(&accessor.key, accessor.accessibility),
      value: accessor.value.as_ref(),
    };
    self.check_field(&spec, state);
  }

  fn check_field(&mut self, spec: &ClassFieldSpec<'_>, state: &mut ClassOrderState) {
    if spec.is_static {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        spec.target_span,
        RULE,
        format!(
          "Static field '{}' is forbidden; define constants or shared state at module scope.",
          spec.label
        ),
      ));
      return;
    }
    if state.seen_method_or_constructor {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        spec.target_span,
        RULE,
        format!(
          "Field '{}' must be declared at the top of the class body above constructor() and all methods.",
          spec.label
        ),
      ));
      return;
    }
    if let Some(init) = spec.value {
      self.check_field_callable_initializer(init, spec.target_span, &spec.label);
    }

    let band = classify_field_band(spec.is_readonly, spec.is_private);
    if band < state.max_field_band {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        spec.target_span,
        RULE,
        format_field_order_message(&spec.label, band, state.max_field_band),
      ));
      return;
    }
    state.max_field_band = band;
  }

  fn check_field_callable_initializer(
    &mut self,
    raw_init: &Expression<'_>,
    target_span: Span,
    label: &str,
  ) {
    let init = unwrap_type_expression(raw_init);
    let invalid = match init {
      Expression::FunctionExpression(_) => true,
      Expression::ArrowFunctionExpression(arrow) => !is_single_this_method_forwarder(arrow),
      _ => false,
    };
    if invalid {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        target_span,
        RULE,
        format!(
          "Function-valued field '{label}' must be a single-statement forwarder to a class method (e.g., '() => {{ this.#method(); }}'); move implementation bodies into methods below constructor()."
        ),
      ));
    }
  }
}

const fn is_private_field(key: &PropertyKey<'_>, accessibility: Option<TSAccessibility>) -> bool {
  matches!(key, PropertyKey::PrivateIdentifier(_))
    || matches!(accessibility, Some(TSAccessibility::Private | TSAccessibility::Protected))
}

const fn classify_field_band(is_readonly: bool, is_private: bool) -> i32 {
  if is_readonly {
    if is_private { FIELD_BAND_PRIVATE_READONLY } else { FIELD_BAND_PUBLIC_READONLY }
  } else if is_private {
    FIELD_BAND_PRIVATE_MUTABLE
  } else {
    FIELD_BAND_PUBLIC_MUTABLE
  }
}

fn format_field_order_message(label: &str, band: i32, max_band: i32) -> String {
  if band <= FIELD_BAND_PRIVATE_READONLY && max_band >= FIELD_BAND_PUBLIC_MUTABLE {
    format!(
      "Readonly field '{label}' must be declared above mutable class fields in readonly-first order."
    )
  } else if band == FIELD_BAND_PUBLIC_READONLY {
    format!(
      "Public readonly field '{label}' must precede '#private' readonly fields (public readonly -> #private readonly -> public mutable -> #private mutable)."
    )
  } else {
    format!(
      "Public mutable field '{label}' must precede '#private' mutable fields (public readonly -> #private readonly -> public mutable -> #private mutable)."
    )
  }
}

fn is_single_this_method_forwarder(arrow: &ArrowFunctionExpression<'_>) -> bool {
  match &arrow.body {
    ArrowFunctionBody::FunctionBody(body) => {
      if body.statements.len() != 1 {
        return false;
      }
      match &body.statements[0] {
        Statement::ExpressionStatement(statement) => is_this_method_call(&statement.expression),
        Statement::ReturnStatement(return_statement) => {
          return_statement.argument.as_ref().is_some_and(is_this_method_call)
        }
        _ => false,
      }
    }
    _ => arrow.body.as_expression().is_some_and(is_this_method_call),
  }
}

fn is_this_method_call(expression: &Expression<'_>) -> bool {
  let Some(call) = as_call_expression(unwrap_type_expression(expression)) else {
    return false;
  };
  let Some(member) = as_member_expression(&call.callee) else {
    return false;
  };
  matches!(member.object(), Expression::ThisExpression(_))
}

#[cfg(test)]
#[path = "class_encapsulation_test.rs"]
mod tests;
