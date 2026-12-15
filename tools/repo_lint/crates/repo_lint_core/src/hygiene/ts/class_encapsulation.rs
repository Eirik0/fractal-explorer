//! `ts-class-encapsulation`: enforce ES2022 `#private` slots, 4-band `PropertyDefinition`s above
//! `constructor()`, constructor-first methods, single-statement forwarder arrow fields, and zero
//! `static` state.

use oxc_ast::ast::{
  AccessorProperty,
  ArrowFunctionBody,
  ArrowFunctionExpression,
  ClassBody,
  ClassElement,
  Expression,
  FormalParameter,
  MethodDefinition,
  MethodDefinitionKind,
  Program,
  PropertyDefinition,
  PropertyKey,
  Statement,
  TSAccessibility,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use super::queries::{as_call_expr, as_member_expr, property_key_name, ts_diag, unwrap_type_expr};
use crate::diagnostics::Diagnostic;

const RULE: &str = "ts-class-encapsulation";

const FIELD_BAND_PUBLIC_READONLY: i32 = 0;
const FIELD_BAND_PRIVATE_READONLY: i32 = 1;
const FIELD_BAND_PUBLIC_MUTABLE: i32 = 2;
const FIELD_BAND_PRIVATE_MUTABLE: i32 = 3;

const METHOD_BAND_STATIC: i32 = 0;
const METHOD_BAND_CONSTRUCTOR: i32 = 1;
const METHOD_BAND_PUBLIC: i32 = 2;
const METHOD_BAND_PRIVATE: i32 = 3;

struct ClassOrderState {
  max_field_band: i32,
  max_method_band: i32,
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
pub(super) fn check(rel: &str, source: &str, program: &Program<'_>, diags: &mut Vec<Diagnostic>) {
  let mut visitor = ClassEncapsulationVisitor { rel, source, diags };
  visitor.visit_program(program);
}

struct ClassEncapsulationVisitor<'a> {
  rel: &'a str,
  source: &'a str,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for ClassEncapsulationVisitor<'_> {
  fn visit_class_body(&mut self, it: &ClassBody<'a>) {
    self.check_class_body(it);
    walk::walk_class_body(self, it);
  }

  fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
    if it.has_modifier() {
      self.diags.push(ts_diag(
        self.rel,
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
    let mut state = ClassOrderState {
      max_field_band: -1,
      max_method_band: -1,
      seen_method_or_constructor: false,
    };

    for element in &body.body {
      match element {
        ClassElement::StaticBlock(block) => {
          self.diags.push(ts_diag(
            self.rel,
            self.source,
            block.span,
            RULE,
            "Class static {} initialization blocks are forbidden; initialize at module scope."
              .to_owned(),
          ));
        }
        ClassElement::PropertyDefinition(prop) => {
          self.check_accessibility(prop.accessibility, false, &prop.key, prop.span);
          if !prop.r#type.is_abstract() {
            self.check_property_field(prop, &mut state);
          }
        }
        ClassElement::AccessorProperty(acc) => {
          self.check_accessibility(acc.accessibility, false, &acc.key, acc.span);
          if !acc.r#type.is_abstract() {
            self.check_accessor_field(acc, &mut state);
          }
        }
        ClassElement::MethodDefinition(method) => {
          let is_ctor = method.kind == MethodDefinitionKind::Constructor;
          self.check_accessibility(method.accessibility, is_ctor, &method.key, method.span);
          if !method.r#type.is_abstract() {
            state.seen_method_or_constructor = true;
            self.check_method_order(method, &mut state);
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
    let Some(acc) = accessibility else {
      return;
    };
    if !matches!(acc, TSAccessibility::Private | TSAccessibility::Protected) {
      return;
    }
    if is_constructor && acc == TSAccessibility::Private {
      return;
    }
    let acc_name = if acc == TSAccessibility::Private { "private" } else { "protected" };
    let (label, target_span) =
      property_key_name(key).unwrap_or_else(|| ("<member>".to_owned(), fallback_span));
    self.diags.push(ts_diag(
      self.rel,
      self.source,
      target_span,
      RULE,
      format!(
        "TypeScript '{acc_name}' modifier on '{label}' is forbidden; use native ES2022 '#private' fields and methods for runtime slot encapsulation."
      ),
    ));
  }

  fn check_property_field(&mut self, prop: &PropertyDefinition<'_>, state: &mut ClassOrderState) {
    let (label, target_span) =
      property_key_name(&prop.key).unwrap_or_else(|| ("<field>".to_owned(), prop.span));
    let spec = ClassFieldSpec {
      label,
      target_span,
      is_static: prop.r#static,
      is_readonly: prop.readonly,
      is_private: is_private_field(&prop.key, prop.accessibility),
      value: prop.value.as_ref(),
    };
    self.check_field(&spec, state);
  }

  fn check_accessor_field(&mut self, acc: &AccessorProperty<'_>, state: &mut ClassOrderState) {
    let (label, target_span) =
      property_key_name(&acc.key).unwrap_or_else(|| ("<field>".to_owned(), acc.span));
    let spec = ClassFieldSpec {
      label,
      target_span,
      is_static: acc.r#static,
      is_readonly: false,
      is_private: is_private_field(&acc.key, acc.accessibility),
      value: acc.value.as_ref(),
    };
    self.check_field(&spec, state);
  }

  fn check_field(&mut self, spec: &ClassFieldSpec<'_>, state: &mut ClassOrderState) {
    if spec.is_static {
      self.diags.push(ts_diag(
        self.rel,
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
      self.diags.push(ts_diag(
        self.rel,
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
      self.diags.push(ts_diag(
        self.rel,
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
    let init = unwrap_type_expr(raw_init);
    let invalid = match init {
      Expression::FunctionExpression(_) => true,
      Expression::ArrowFunctionExpression(arrow) => !is_single_this_method_forwarder(arrow),
      _ => false,
    };
    if invalid {
      self.diags.push(ts_diag(
        self.rel,
        self.source,
        target_span,
        RULE,
        format!(
          "Function-valued field '{label}' must be a single-statement forwarder to a class method (e.g., '() => {{ this.#method(); }}'); move implementation bodies into methods below constructor()."
        ),
      ));
    }
  }

  fn check_method_order(&mut self, method: &MethodDefinition<'_>, state: &mut ClassOrderState) {
    let (label, target_span) = if method.kind == MethodDefinitionKind::Constructor {
      ("constructor".to_owned(), method.key.span())
    } else {
      property_key_name(&method.key).unwrap_or_else(|| ("<method>".to_owned(), method.span))
    };
    let band = classify_method_band(method);
    if band < state.max_method_band {
      self.diags.push(ts_diag(
        self.rel,
        self.source,
        target_span,
        RULE,
        format!(
          "Method '{label}' is out of order; order class callables as static factories -> constructor() -> public methods -> #private methods."
        ),
      ));
      return;
    }
    state.max_method_band = band;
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

const fn classify_method_band(method: &MethodDefinition<'_>) -> i32 {
  if matches!(method.kind, MethodDefinitionKind::Constructor) {
    return METHOD_BAND_CONSTRUCTOR;
  }
  if matches!(method.key, PropertyKey::PrivateIdentifier(_))
    || matches!(method.accessibility, Some(TSAccessibility::Private | TSAccessibility::Protected))
  {
    return METHOD_BAND_PRIVATE;
  }
  if method.r#static { METHOD_BAND_STATIC } else { METHOD_BAND_PUBLIC }
}

fn is_single_this_method_forwarder(arrow: &ArrowFunctionExpression<'_>) -> bool {
  match &arrow.body {
    ArrowFunctionBody::FunctionBody(body) => {
      if body.statements.len() != 1 {
        return false;
      }
      match &body.statements[0] {
        Statement::ExpressionStatement(stmt) => is_this_method_call(&stmt.expression),
        Statement::ReturnStatement(ret) => ret.argument.as_ref().is_some_and(is_this_method_call),
        _ => false,
      }
    }
    _ => arrow.body.as_expression().is_some_and(is_this_method_call),
  }
}

fn is_this_method_call(expr: &Expression<'_>) -> bool {
  let Some(call) = as_call_expr(unwrap_type_expr(expr)) else {
    return false;
  };
  let Some(member) = as_member_expr(&call.callee) else {
    return false;
  };
  matches!(member.object(), Expression::ThisExpression(_))
}

#[cfg(test)]
#[path = "class_encapsulation_test.rs"]
mod tests;
