//! TypeScript function-boundary-stopped TDZ Public-First and same-tier Call-DAG Stepdown checks.

use std::collections::{BTreeMap, BTreeSet};

use oxc_ast::ast::{
  ArrowFunctionExpression,
  Class,
  ClassElement,
  Declaration,
  Expression,
  Function,
  MethodDefinition,
  MethodDefinitionKind,
  ModuleDeclaration,
  Program,
  PropertyKey,
  Statement,
  TSAccessibility,
  VariableDeclaration,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;

use super::queries::{property_key_name, span_to_byte_span, ts_diagnostic};
use crate::config::line_number_at_offset;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};
use crate::rules::ordering::{BandEntry, check_monotonic_bands};
use crate::rules::stepdown::{StepdownNode, check_tiered_call_dag_stepdown};

pub(super) fn check_ts_outline(
  path: &RepoPath,
  source: &str,
  program: &Program<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  check_ts_import_band(path, source, &program.body, diagnostics);
  check_ts_module_stepdown(path, source, &program.body, diagnostics);
  let mut class_visitor = TsClassOutlineVisitor { path, source, diagnostics };
  class_visitor.visit_program(program);
}

struct TsClassOutlineVisitor<'a> {
  path: &'a RepoPath,
  source: &'a str,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for TsClassOutlineVisitor<'_> {
  fn visit_class(&mut self, it: &Class<'a>) {
    check_ts_class_stepdown(self.path, self.source, it, self.diagnostics);
    walk::walk_class(self, it);
  }
}

#[derive(Clone, Copy)]
enum TsCallableBody<'a, 'b> {
  Function(&'b Function<'a>),
  Arrow(&'b ArrowFunctionExpression<'a>),
}

struct TopLevelDefinition<'a, 'b> {
  name: String,
  is_public: bool,
  line: usize,
  span: ByteSpan,
  callable: Option<TsCallableBody<'a, 'b>>,
}

struct DefinitionOrderEntry {
  statement_index: usize,
  name: String,
  is_public: bool,
  line: usize,
  span: ByteSpan,
}

struct TsFnItem<'a, 'b> {
  name: String,
  is_public: bool,
  line: usize,
  span: ByteSpan,
  callable: TsCallableBody<'a, 'b>,
}

fn check_ts_import_band(
  path: &RepoPath,
  source: &str,
  statements: &[Statement<'_>],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut seen_non_import = false;
  for statement in statements {
    if let Some(ModuleDeclaration::ImportDeclaration(import_declaration)) =
      statement.as_module_declaration()
    {
      if seen_non_import {
        diagnostics.push(ts_diagnostic(
          path,
          source,
          import_declaration.span,
          "ts-import-band",
          "Import declarations must stay in the top module import band.".to_owned(),
        ));
      }
    } else {
      seen_non_import = true;
    }
  }
}

fn check_ts_module_stepdown(
  path: &RepoPath,
  source: &str,
  statements: &[Statement<'_>],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut definitions: Vec<DefinitionOrderEntry> = Vec::new();
  let mut fn_items: Vec<TsFnItem<'_, '_>> = Vec::new();
  let mut private_fn_map: BTreeMap<String, TsCallableBody<'_, '_>> = BTreeMap::new();

  for (index, statement) in statements.iter().enumerate() {
    for top in classify_top_level_definitions(source, statement) {
      definitions.push(DefinitionOrderEntry {
        statement_index: index,
        name: top.name.clone(),
        is_public: top.is_public,
        line: top.line,
        span: top.span,
      });
      if let Some(callable) = top.callable {
        if !top.is_public {
          private_fn_map.insert(top.name.clone(), callable);
        }
        fn_items.push(TsFnItem {
          name: top.name,
          is_public: top.is_public,
          line: top.line,
          span: top.span,
          callable,
        });
      }
    }
  }
  if definitions.is_empty() {
    return;
  }

  let candidate_names: BTreeSet<String> = definitions.iter().map(|d| d.name.clone()).collect();
  let load_exempt =
    compute_tdz_exempt_privates(statements, &definitions, &candidate_names, &private_fn_map);
  let mut first_call_time_private: Option<(String, usize)> = None;
  for definition in &definitions {
    if !definition.is_public {
      if !load_exempt.contains(&definition.name) && first_call_time_private.is_none() {
        first_call_time_private = Some((definition.name.clone(), definition.line));
      }
    } else if let Some((private_name, private_line)) = &first_call_time_private {
      diagnostics.push(
        Diagnostic::error(
          path,
          definition.line,
          "ts-public-first",
          format!(
            "Exported item '{}' appears after call-time private helper '{private_name}' (line {private_line}).",
            definition.name
          ),
        )
        .with_span(definition.span),
      );
    }
  }

  check_ts_fn_tiers(path, &fn_items, diagnostics);
}

fn compute_tdz_exempt_privates<'a>(
  statements: &[Statement<'a>],
  definitions: &[DefinitionOrderEntry],
  candidates: &BTreeSet<String>,
  private_fns: &BTreeMap<String, TsCallableBody<'a, '_>>,
) -> BTreeSet<String> {
  let Some(last_pub_index) =
    definitions.iter().filter(|d| d.is_public).map(|d| d.statement_index).max()
  else {
    return BTreeSet::new();
  };

  let mut tdz = TdzCollector { candidates, refs: BTreeSet::new(), calls: BTreeSet::new() };
  for (index, statement) in statements.iter().enumerate() {
    let is_callable_or_class = is_function_or_class_statement(statement);
    if index <= last_pub_index || !is_callable_or_class {
      collect_statement_tdz(statement, &mut tdz);
    }
  }

  let mut exempt = tdz.refs;
  let mut worklist: Vec<String> =
    tdz.calls.into_iter().filter(|name| private_fns.contains_key(name)).collect();
  let private_names: BTreeSet<&str> = private_fns.keys().map(String::as_str).collect();
  while let Some(current) = worklist.pop() {
    exempt.insert(current.clone());
    if let Some(callable) = private_fns.get(&current) {
      for callee in collect_ts_body_refs(*callable, &private_names, false) {
        if exempt.insert(callee.clone()) {
          worklist.push(callee);
        }
      }
    }
  }
  exempt
}

fn classify_top_level_definitions<'a, 'b>(
  source: &str,
  statement: &'b Statement<'a>,
) -> Vec<TopLevelDefinition<'a, 'b>> {
  if let Some(module_declaration) = statement.as_module_declaration() {
    return match module_declaration {
      ModuleDeclaration::ExportDeclaration(exp) => {
        extract_declaration_infos(source, &exp.declaration, true)
      }
      ModuleDeclaration::ExportDefaultDeclaration(default_export) => {
        let span = span_to_byte_span(default_export.span, source.len());
        let line = line_number_at_offset(source, span.start());
        let callable = match &default_export.declaration {
          oxc_ast::ast::ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
            Some(TsCallableBody::Function(f.as_ref()))
          }
          _ => default_export.declaration.as_expression().and_then(extract_callable_expression),
        };
        vec![TopLevelDefinition {
          name: "default".to_owned(),
          is_public: true,
          line,
          span,
          callable,
        }]
      }
      _ => Vec::new(),
    };
  }
  if let Some(declaration) = statement.as_declaration() {
    return extract_declaration_infos(source, declaration, false);
  }
  Vec::new()
}

fn extract_declaration_infos<'a, 'b>(
  source: &str,
  declaration: &'b Declaration<'a>,
  is_exported: bool,
) -> Vec<TopLevelDefinition<'a, 'b>> {
  match declaration {
    Declaration::FunctionDeclaration(function) => function
      .id
      .as_ref()
      .map(|id| {
        let span = span_to_byte_span(id.span, source.len());
        let line = line_number_at_offset(source, span.start());
        TopLevelDefinition {
          name: id.name.to_string(),
          is_public: is_exported,
          line,
          span,
          callable: Some(TsCallableBody::Function(function)),
        }
      })
      .into_iter()
      .collect(),
    Declaration::ClassDeclaration(cls) => cls
      .id
      .as_ref()
      .map(|id| {
        let span = span_to_byte_span(id.span, source.len());
        let line = line_number_at_offset(source, span.start());
        TopLevelDefinition {
          name: id.name.to_string(),
          is_public: is_exported,
          line,
          span,
          callable: None,
        }
      })
      .into_iter()
      .collect(),
    Declaration::VariableDeclaration(variable_declaration) => variable_declaration
      .declarations
      .iter()
      .filter_map(|declarator| {
        let id = declarator.id.get_binding_identifier()?;
        let callable = declarator.init.as_ref().and_then(extract_callable_expression);
        if !is_exported && callable.is_none() {
          return None;
        }
        let span = span_to_byte_span(id.span, source.len());
        let line = line_number_at_offset(source, span.start());
        Some(TopLevelDefinition {
          name: id.name.to_string(),
          is_public: is_exported,
          line,
          span,
          callable,
        })
      })
      .collect(),
    _ => Vec::new(),
  }
}

fn is_function_or_class_statement(statement: &Statement<'_>) -> bool {
  let declaration =
    if let Some(ModuleDeclaration::ExportDeclaration(exp)) = statement.as_module_declaration() {
      Some(&exp.declaration)
    } else {
      statement.as_declaration()
    };
  match declaration {
    Some(Declaration::FunctionDeclaration(_) | Declaration::ClassDeclaration(_)) => true,
    Some(Declaration::VariableDeclaration(variable_declaration)) => {
      is_all_callable_variable_declaration(variable_declaration)
    }
    _ => false,
  }
}

fn is_all_callable_variable_declaration(variable_declaration: &VariableDeclaration<'_>) -> bool {
  !variable_declaration.declarations.is_empty()
    && variable_declaration
      .declarations
      .iter()
      .all(|d| d.init.as_ref().is_some_and(|e| extract_callable_expression(e).is_some()))
}

fn extract_callable_expression<'a, 'b>(
  expression: &'b Expression<'a>,
) -> Option<TsCallableBody<'a, 'b>> {
  match expression {
    Expression::ArrowFunctionExpression(arrow) => Some(TsCallableBody::Arrow(arrow)),
    Expression::FunctionExpression(function) => Some(TsCallableBody::Function(function)),
    Expression::ParenthesizedExpression(paren) => extract_callable_expression(&paren.expression),
    Expression::TSAsExpression(ts_as) => extract_callable_expression(&ts_as.expression),
    Expression::TSSatisfiesExpression(ts_sat) => extract_callable_expression(&ts_sat.expression),
    _ => None,
  }
}

fn collect_statement_tdz(statement: &Statement<'_>, collector: &mut TdzCollector<'_>) {
  if let Some(ModuleDeclaration::ExportDeclaration(exp)) = statement.as_module_declaration() {
    collect_declaration_tdz(&exp.declaration, collector);
  } else if let Some(declaration) = statement.as_declaration() {
    collect_declaration_tdz(declaration, collector);
  } else {
    collector.visit_statement(statement);
  }
}

fn collect_declaration_tdz(declaration: &Declaration<'_>, collector: &mut TdzCollector<'_>) {
  match declaration {
    Declaration::FunctionDeclaration(_)
    | Declaration::TSInterfaceDeclaration(_)
    | Declaration::TSTypeAliasDeclaration(_) => {}
    Declaration::ClassDeclaration(cls) => {
      for decorator in &cls.decorators {
        collector.visit_decorator(decorator);
      }
      if let Some(heritage) = &cls.heritage {
        collector.visit_class_heritage(heritage);
      }
    }
    Declaration::VariableDeclaration(variable_declaration) => {
      collector.visit_variable_declaration(variable_declaration);
    }
    _ => collector.visit_declaration(declaration),
  }
}

struct TdzCollector<'a> {
  candidates: &'a BTreeSet<String>,
  refs: BTreeSet<String>,
  calls: BTreeSet<String>,
}

impl<'a> Visit<'a> for TdzCollector<'_> {
  fn visit_function(&mut self, _it: &Function<'a>, _flags: oxc_syntax::scope::ScopeFlags) {}

  fn visit_arrow_function_expression(&mut self, _it: &ArrowFunctionExpression<'a>) {}

  fn visit_identifier_reference(&mut self, it: &oxc_ast::ast::IdentifierReference<'a>) {
    let name = it.name.as_str();
    if self.candidates.contains(name) {
      self.refs.insert(name.to_owned());
    }
  }

  fn visit_call_expression(&mut self, it: &oxc_ast::ast::CallExpression<'a>) {
    if let Expression::Identifier(id) = &it.callee
      && self.candidates.contains(id.name.as_str())
    {
      self.calls.insert(id.name.to_string());
    }
    walk::walk_call_expression(self, it);
  }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum ClassMethodTier {
  Static = 0,
  Constructor = 1,
  Public = 2,
  Private = 3,
}

struct TsClassMethod<'a, 'b> {
  name: String,
  tier: ClassMethodTier,
  line: usize,
  span: ByteSpan,
  callable: TsCallableBody<'a, 'b>,
}

fn check_ts_class_stepdown(
  path: &RepoPath,
  source: &str,
  cls: &Class<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let cls_name = cls.id.as_ref().map_or_else(|| "<anonymous>".to_owned(), |id| id.name.to_string());
  let mut methods: Vec<TsClassMethod<'_, '_>> = Vec::new();

  for element in &cls.body.body {
    if let ClassElement::MethodDefinition(method) = element
      && !method.r#type.is_abstract()
    {
      let Some((name, tier, target_span)) = classify_class_method(method) else {
        continue;
      };
      let span = span_to_byte_span(target_span, source.len());
      let line = line_number_at_offset(source, span.start());
      methods.push(TsClassMethod {
        name,
        tier,
        line,
        span,
        callable: TsCallableBody::Function(&method.value),
      });
    }
  }

  let bands: Vec<BandEntry<'_, ClassMethodTier>> = methods
    .iter()
    .map(|item| BandEntry {
      name: item.name.as_str(),
      tier: item.tier,
      line: item.line,
      span: Some(item.span),
    })
    .collect();
  check_monotonic_bands(
    &bands,
    |entry, previous| {
      let (rule, message) = if previous.tier == ClassMethodTier::Private
        && entry.tier == ClassMethodTier::Public
      {
        (
          "ts-public-first",
          format!(
            "Public method '{cls_name}.{}' appears after private method '{}' (line {}).",
            entry.name, previous.name, previous.line
          ),
        )
      } else {
        (
          "ts-constructor-first",
          format!(
            "Out-of-order callable '{cls_name}.{}' after '{}' (line {}); order class methods as `static` factories -> `constructor()` -> `public` methods -> `#private` methods.",
            entry.name, previous.name, previous.line
          ),
        )
      };
      let diagnostic = Diagnostic::error(path, entry.line, rule, message);
      match entry.span {
        Some(span) => diagnostic.with_span(span),
        None => diagnostic,
      }
    },
    diagnostics,
  );
  check_ts_class_method_dag(path, &methods, diagnostics);
}

fn classify_class_method(
  method: &MethodDefinition<'_>,
) -> Option<(String, ClassMethodTier, oxc_span::Span)> {
  if method.kind == MethodDefinitionKind::Constructor {
    return Some(("constructor".to_owned(), ClassMethodTier::Constructor, method.key.span()));
  }
  match &method.key {
    PropertyKey::PrivateIdentifier(private_identifier) => Some((
      format!("#{}", private_identifier.name),
      ClassMethodTier::Private,
      private_identifier.span,
    )),
    _ => property_key_name(&method.key).map(|(name, span)| {
      let is_private =
        matches!(method.accessibility, Some(TSAccessibility::Private | TSAccessibility::Protected));
      let tier = if is_private {
        ClassMethodTier::Private
      } else if method.r#static {
        ClassMethodTier::Static
      } else {
        ClassMethodTier::Public
      };
      (name, tier, span)
    }),
  }
}

fn check_ts_class_method_dag(
  path: &RepoPath,
  methods: &[TsClassMethod<'_, '_>],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let nodes: Vec<StepdownNode<'_, u8, TsCallableBody<'_, '_>>> = methods
    .iter()
    .map(|item| {
      let dag_bucket = match item.tier {
        ClassMethodTier::Static => 0,
        ClassMethodTier::Public => 1,
        // Include `constructor()` as a top-level caller into `#private` Call-DAG Stepdown.
        ClassMethodTier::Constructor | ClassMethodTier::Private => 2,
      };
      StepdownNode {
        name: item.name.as_str(),
        tier: dag_bucket,
        line: item.line,
        span: Some(item.span),
        body: item.callable,
      }
    })
    .collect();
  check_tiered_call_dag_stepdown(
    path,
    "ts-call-stepdown",
    &nodes,
    |callable, tier_names| collect_ts_body_refs(callable, tier_names, true),
    diagnostics,
  );
}

fn check_ts_fn_tiers(
  path: &RepoPath,
  items: &[TsFnItem<'_, '_>],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let nodes: Vec<StepdownNode<'_, u8, TsCallableBody<'_, '_>>> = items
    .iter()
    .map(|item| StepdownNode {
      name: item.name.as_str(),
      tier: u8::from(!item.is_public),
      line: item.line,
      span: Some(item.span),
      body: item.callable,
    })
    .collect();
  check_tiered_call_dag_stepdown(
    path,
    "ts-call-stepdown",
    &nodes,
    |callable, tier_names| collect_ts_body_refs(callable, tier_names, false),
    diagnostics,
  );
}

fn collect_ts_body_refs(
  callable: TsCallableBody<'_, '_>,
  tier_names: &BTreeSet<&str>,
  same_receiver_only: bool,
) -> BTreeSet<String> {
  let mut visitor = TsRefCollector { tier_names, same_receiver_only, found: BTreeSet::new() };
  match callable {
    TsCallableBody::Function(function) => {
      if let Some(body) = &function.body {
        visitor.visit_function_body(body);
      }
    }
    TsCallableBody::Arrow(arrow) => {
      visitor.visit_arrow_function_expression(arrow);
    }
  }
  visitor.found
}

struct TsRefCollector<'a> {
  tier_names: &'a BTreeSet<&'a str>,
  same_receiver_only: bool,
  found: BTreeSet<String>,
}

impl<'a> Visit<'a> for TsRefCollector<'_> {
  fn visit_class(&mut self, _it: &Class<'a>) {}

  fn visit_identifier_reference(&mut self, it: &oxc_ast::ast::IdentifierReference<'a>) {
    if !self.same_receiver_only && self.tier_names.contains(it.name.as_str()) {
      self.found.insert(it.name.to_string());
    }
  }

  fn visit_static_member_expression(&mut self, it: &oxc_ast::ast::StaticMemberExpression<'a>) {
    if self.same_receiver_only && matches!(it.object, Expression::ThisExpression(_)) {
      let name = it.property.name.as_str();
      if self.tier_names.contains(name) {
        self.found.insert(name.to_owned());
      }
    }
    walk::walk_static_member_expression(self, it);
  }

  fn visit_private_field_expression(&mut self, it: &oxc_ast::ast::PrivateFieldExpression<'a>) {
    if self.same_receiver_only && matches!(it.object, Expression::ThisExpression(_)) {
      let key = format!("#{}", it.field.name);
      if self.tier_names.contains(key.as_str()) {
        self.found.insert(key);
      }
    }
    walk::walk_private_field_expression(self, it);
  }
}

#[cfg(test)]
#[path = "outline_test.rs"]
mod tests;
