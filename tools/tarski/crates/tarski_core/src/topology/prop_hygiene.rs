//! Tier-1 property-test case-count bounds (`prop-case-bound`), contiguous trailing property bands
//! (`test-prop-tail-band`), and `.proptest-regressions` artifact bans across Rust and TypeScript.

use std::collections::BTreeSet;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
  Argument,
  ArrowFunctionBody,
  CallExpression,
  Expression,
  ImportDeclarationSpecifier,
  ModuleDeclaration,
  ObjectPropertyKind,
  PropertyKey,
  Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::{Attribute, Item, Path as SynPath};

use crate::config::{has_extension, line_number_at_offset};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::rules::{RULE_PROP_CASE_BOUND, RULE_TEST_PROP_TAIL_BAND};
use crate::vfs::RepoVfs;

const MAX_TIER1_FC_RUNS: u32 = 200;
const MAX_TIER1_PROPTEST_CASES: u32 = 64;

pub(super) fn check_property_test_hygiene(
  vfs: &RepoVfs,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  for path in vfs.files() {
    check_property_test_hygiene_file(vfs, path, diagnostics)?;
  }
  Ok(())
}

pub(super) fn check_property_test_hygiene_file(
  vfs: &RepoVfs,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if path.as_str().ends_with(".proptest-regressions") {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "proptest-regressions",
      "Committed `.proptest-regressions` file is forbidden; encode regressions as deterministic unit tests.",
    ));
    return Ok(());
  }
  if !is_tier1_unit_test_file(path.as_str()) {
    return Ok(());
  }
  if has_extension(path.as_str(), "rs") {
    let source = vfs.read_utf8(path)?;
    check_rust_test_file(path, source, diagnostics);
  } else if has_extension(path.as_str(), "ts") {
    let source = vfs.read_utf8(path)?;
    check_ts_test_file(path, source, diagnostics);
  }
  Ok(())
}

fn is_tier1_unit_test_file(path: &str) -> bool {
  let wrapped = format!("/{path}");
  if has_extension(path, "rs") && wrapped.contains("/tests/") {
    return false;
  }
  if wrapped.contains("/testing/") {
    return path.ends_with("_test.rs") || path.ends_with("_test.ts");
  }
  if path.ends_with("_test.rs") || path.ends_with("_test.ts") {
    return true;
  }
  (has_extension(path, "rs") || has_extension(path, "ts"))
    && path.rsplit_once('/').is_some_and(|(dir, _)| {
      dir.split('/').any(|segment| segment.ends_with("_test") && segment != "_test")
    })
}

fn check_rust_test_file(path: &RepoPath, source: &str, diagnostics: &mut Vec<Diagnostic>) {
  let Ok(parsed) = syn::parse_file(source) else {
    return;
  };
  let mut first_proptest_line: Option<usize> = None;
  check_rust_item_sequence(path, &parsed.items, &mut first_proptest_line, diagnostics);
}

fn check_rust_item_sequence(
  path: &RepoPath,
  items: &[Item],
  first_proptest_line: &mut Option<usize>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  for item in items {
    match item {
      Item::Macro(item_macro) if is_proptest_macro(&item_macro.mac.path) => {
        let line = item_macro.mac.path.span().start().line;
        if first_proptest_line.is_none() {
          *first_proptest_line = Some(line);
        }
        let valid_cases = extract_proptest_cases(&item_macro.mac.tokens)
          .is_some_and(|cases| (1..=MAX_TIER1_PROPTEST_CASES).contains(&cases));
        if !valid_cases {
          diagnostics.push(Diagnostic::error(
            path,
            line,
            RULE_PROP_CASE_BOUND,
            format!(
              "Tier-1 `proptest!` block must configure `ProptestConfig::with_cases(1..={MAX_TIER1_PROPTEST_CASES})` (move heavy sweeps to `tests/it/` under `deep-tests`)."
            ),
          ));
        }
      }
      Item::Fn(item_fn) if has_rust_test_attribute(&item_fn.attrs) => {
        if let Some(prop_line) = *first_proptest_line {
          let fn_line = item_fn.sig.ident.span().start().line;
          diagnostics.push(Diagnostic::error(
            path,
            fn_line,
            RULE_TEST_PROP_TAIL_BAND,
            format!(
              "Deterministic `#[test]` function '{}' appears after `proptest!` block (line {prop_line}); keep property tests in a contiguous tail band.",
              item_fn.sig.ident
            ),
          ));
        }
      }
      Item::Mod(item_mod) => {
        if let Some((_, inner_items)) = &item_mod.content {
          check_rust_item_sequence(path, inner_items, first_proptest_line, diagnostics);
        }
      }
      _ => {}
    }
  }
}

fn is_proptest_macro(path: &SynPath) -> bool {
  path.segments.last().is_some_and(|segment| segment.ident == "proptest")
}

fn extract_proptest_cases(tokens: &TokenStream) -> Option<u32> {
  let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
  let mut index = 0;
  while index < trees.len() {
    match &trees[index] {
      TokenTree::Ident(identifier) if identifier == "with_cases" => {
        if let Some(TokenTree::Group(grp)) = trees.get(index + 1)
          && grp.delimiter() == Delimiter::Parenthesis
          && let Some(value) = parse_single_u32_group(&grp.stream())
        {
          return Some(value);
        }
      }
      TokenTree::Ident(identifier) if identifier == "cases" => {
        if trees.get(index + 1).is_some_and(|token| token.to_string() == ":")
          && let Some(TokenTree::Literal(literal)) = trees.get(index + 2)
          && let Some(value) = parse_clean_u32(&literal.to_string())
        {
          return Some(value);
        }
      }
      TokenTree::Group(grp) => {
        if let Some(found) = extract_proptest_cases(&grp.stream()) {
          return Some(found);
        }
      }
      _ => {}
    }
    index += 1;
  }
  None
}

fn parse_single_u32_group(stream: &TokenStream) -> Option<u32> {
  let mut iter = stream.clone().into_iter();
  let first = iter.next()?;
  if iter.next().is_some() {
    return None;
  }
  if let TokenTree::Literal(literal) = first {
    return parse_clean_u32(&literal.to_string());
  }
  None
}

fn parse_clean_u32(raw: &str) -> Option<u32> {
  let digits: String =
    raw.trim_end_matches("u32").trim_end_matches("usize").chars().filter(|&c| c != '_').collect();
  digits.parse::<u32>().ok()
}

fn has_rust_test_attribute(attributes: &[Attribute]) -> bool {
  attributes.iter().any(|attribute| {
    attribute.path().segments.last().is_some_and(|segment| segment.ident == "test")
  })
}

#[derive(Default)]
struct FastCheckBindings {
  namespaces: BTreeSet<String>,
  direct_asserts: BTreeSet<String>,
}

fn check_ts_test_file(path: &RepoPath, source: &str, diagnostics: &mut Vec<Diagnostic>) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path.as_str()) else {
    return;
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  if !parsed.diagnostics.is_empty() {
    return;
  }
  let bindings = collect_fast_check_bindings(&parsed.program.body);
  if bindings.namespaces.is_empty() && bindings.direct_asserts.is_empty() {
    return;
  }
  let mut context = TsPropertyScanContext {
    path,
    source,
    bindings: &bindings,
    first_prop_it_line: None,
    diagnostics,
  };
  check_ts_test_statements(&parsed.program.body, &mut context);
}

fn collect_fast_check_bindings(statements: &[Statement<'_>]) -> FastCheckBindings {
  let mut bindings = FastCheckBindings::default();
  for statement in statements {
    let Some(ModuleDeclaration::ImportDeclaration(import_declaration)) =
      statement.as_module_declaration()
    else {
      continue;
    };
    if import_declaration.source.value != "fast-check" {
      continue;
    }
    let Some(specs) = &import_declaration.specifiers else {
      continue;
    };
    for spec in specs {
      match spec {
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
          bindings.namespaces.insert(ns.local.name.as_str().to_owned());
        }
        ImportDeclarationSpecifier::ImportDefaultSpecifier(default_specifier) => {
          bindings.namespaces.insert(default_specifier.local.name.as_str().to_owned());
        }
        ImportDeclarationSpecifier::ImportSpecifier(named) if named.imported.name() == "assert" => {
          bindings.direct_asserts.insert(named.local.name.as_str().to_owned());
        }
        ImportDeclarationSpecifier::ImportSpecifier(_) => {}
      }
    }
  }
  bindings
}

struct TsPropertyScanContext<'b> {
  path: &'b RepoPath,
  source: &'b str,
  bindings: &'b FastCheckBindings,
  first_prop_it_line: Option<usize>,
  diagnostics: &'b mut Vec<Diagnostic>,
}

fn check_ts_test_statements(statements: &[Statement<'_>], context: &mut TsPropertyScanContext<'_>) {
  for statement in statements {
    if let Statement::ExpressionStatement(expression_statement) = statement
      && let Some(call) = unwrap_bdd_call(&expression_statement.expression)
    {
      if is_bdd_callee(&call.callee, "describe")
        && let Some(body_statements) = extract_callback_statements(call)
      {
        check_ts_test_statements(body_statements, context);
        continue;
      }
      if is_bdd_callee(&call.callee, "it") || is_bdd_callee(&call.callee, "test") {
        let it_line =
          line_number_at_offset(context.source, usize::try_from(call.span.start).unwrap_or(0));
        let mut finder = FcAssertFinder {
          path: context.path,
          source: context.source,
          bindings: context.bindings,
          found_any: false,
          diagnostics: context.diagnostics,
        };
        finder.visit_call_expression(call);
        if finder.found_any {
          if context.first_prop_it_line.is_none() {
            context.first_prop_it_line = Some(it_line);
          }
        } else if let Some(prop_line) = context.first_prop_it_line {
          context.diagnostics.push(Diagnostic::error(
            context.path,
            it_line,
            RULE_TEST_PROP_TAIL_BAND,
            format!(
              "Deterministic test case appears after `fast-check` property test (line {prop_line}); keep property tests in a contiguous tail band."
            ),
          ));
        }
        continue;
      }
    }
    let mut finder = FcAssertFinder {
      path: context.path,
      source: context.source,
      bindings: context.bindings,
      found_any: false,
      diagnostics: context.diagnostics,
    };
    finder.visit_statement(statement);
  }
}

fn unwrap_bdd_call<'a, 'b>(expression: &'b Expression<'a>) -> Option<&'b CallExpression<'a>> {
  match expression {
    Expression::CallExpression(call) => Some(call),
    Expression::UnaryExpression(unary) => unwrap_bdd_call(&unary.argument),
    Expression::AwaitExpression(aw) => unwrap_bdd_call(&aw.argument),
    Expression::ParenthesizedExpression(paren) => unwrap_bdd_call(&paren.expression),
    _ => None,
  }
}

fn is_bdd_callee(callee: &Expression<'_>, expected: &str) -> bool {
  match callee {
    Expression::Identifier(id) => id.name == expected,
    Expression::StaticMemberExpression(mem) => {
      matches!(&mem.object, Expression::Identifier(id) if id.name == expected)
    }
    _ => false,
  }
}

fn extract_callback_statements<'a, 'b>(
  call: &'b CallExpression<'a>,
) -> Option<&'b [Statement<'a>]> {
  for arg in &call.arguments {
    let Some(expression) = arg.as_expression() else {
      continue;
    };
    match expression {
      Expression::ArrowFunctionExpression(arrow) => {
        if let ArrowFunctionBody::FunctionBody(body) = &arrow.body {
          return Some(&body.statements);
        }
      }
      Expression::FunctionExpression(function) => {
        if let Some(body) = &function.body {
          return Some(&body.statements);
        }
      }
      _ => {}
    }
  }
  None
}

struct FcAssertFinder<'b> {
  path: &'b RepoPath,
  source: &'b str,
  bindings: &'b FastCheckBindings,
  found_any: bool,
  diagnostics: &'b mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for FcAssertFinder<'_> {
  fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
    if is_fc_assert_callee(&call.callee, self.bindings) {
      self.found_any = true;
      if !has_valid_runs_count_arg(call) {
        let line =
          line_number_at_offset(self.source, usize::try_from(call.span.start).unwrap_or(0));
        self.diagnostics.push(Diagnostic::error(
          self.path,
          line,
          RULE_PROP_CASE_BOUND,
          format!(
            "Tier-1 `fast-check` assertion must pass `{{ numRuns: 1..{MAX_TIER1_FC_RUNS} }}` as its second argument."
          ),
        ));
      }
    }
    walk::walk_call_expression(self, call);
  }
}

fn is_fc_assert_callee(callee: &Expression<'_>, bindings: &FastCheckBindings) -> bool {
  match callee {
    Expression::Identifier(id) => bindings.direct_asserts.contains(id.name.as_str()),
    Expression::StaticMemberExpression(mem) => {
      mem.property.name == "assert"
        && matches!(
          &mem.object,
          Expression::Identifier(object_identifier)
            if bindings.namespaces.contains(object_identifier.name.as_str())
        )
    }
    _ => false,
  }
}

fn has_valid_runs_count_arg(call: &CallExpression<'_>) -> bool {
  let Some(second_expression) = call.arguments.get(1).and_then(Argument::as_expression) else {
    return false;
  };
  let Some(object) = unwrap_object_expression(second_expression) else {
    return false;
  };
  for property_kind in &object.properties {
    if let ObjectPropertyKind::ObjectProperty(property) = property_kind
      && is_runs_count_key(&property.key)
      && let Expression::NumericLiteral(number) = &property.value
    {
      let value = number.value;
      return value.is_finite()
        && value.floor().to_bits() == value.to_bits()
        && value >= 1.0
        && value <= f64::from(MAX_TIER1_FC_RUNS);
    }
  }
  false
}

fn unwrap_object_expression<'a, 'b>(
  expression: &'b Expression<'a>,
) -> Option<&'b oxc_ast::ast::ObjectExpression<'a>> {
  match expression {
    Expression::ObjectExpression(object) => Some(object),
    Expression::ParenthesizedExpression(paren) => unwrap_object_expression(&paren.expression),
    Expression::TSAsExpression(ts_as) => unwrap_object_expression(&ts_as.expression),
    Expression::TSSatisfiesExpression(ts_sat) => unwrap_object_expression(&ts_sat.expression),
    _ => None,
  }
}

fn is_runs_count_key(key: &PropertyKey<'_>) -> bool {
  key.static_name().is_some_and(|name| name.as_str() == Some("numRuns"))
}

#[cfg(test)]
#[path = "prop_hygiene_test.rs"]
mod tests;
