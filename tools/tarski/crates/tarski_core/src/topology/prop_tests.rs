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

use crate::config::{has_ext, line_number_at_offset};
use crate::diagnostics::{Diagnostic, LintError, RepoPath};
use crate::rules::{RULE_PROP_CASE_BOUND, RULE_TEST_PROP_TAIL_BAND};
use crate::vfs::RepoVfs;

const MAX_TIER1_FC_RUNS: u32 = 200;
const MAX_TIER1_PROPTEST_CASES: u32 = 64;

pub(super) fn check_property_test_hygiene(
  vfs: &RepoVfs,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  for rel in vfs.files() {
    check_property_test_hygiene_file(vfs, rel, diags)?;
  }
  Ok(())
}

pub(super) fn check_property_test_hygiene_file(
  vfs: &RepoVfs,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if rel.as_str().ends_with(".proptest-regressions") {
    diags.push(Diagnostic::error(
      rel,
      1,
      "proptest-regressions",
      "Committed `.proptest-regressions` file is forbidden; encode regressions as deterministic unit tests.",
    ));
    return Ok(());
  }
  if !is_tier1_unit_test_file(rel.as_str()) {
    return Ok(());
  }
  if has_ext(rel.as_str(), "rs") {
    let source = vfs.read_utf8(rel)?;
    check_rust_test_file(rel, source, diags);
  } else if has_ext(rel.as_str(), "ts") {
    let source = vfs.read_utf8(rel)?;
    check_ts_test_file(rel, source, diags);
  }
  Ok(())
}

fn is_tier1_unit_test_file(rel: &str) -> bool {
  let wrapped = format!("/{rel}");
  if has_ext(rel, "rs") && wrapped.contains("/tests/") {
    return false;
  }
  if wrapped.contains("/testing/") {
    return rel.ends_with("_test.rs") || rel.ends_with("_test.ts");
  }
  if rel.ends_with("_test.rs") || rel.ends_with("_test.ts") {
    return true;
  }
  (has_ext(rel, "rs") || has_ext(rel, "ts"))
    && rel
      .rsplit_once('/')
      .is_some_and(|(dir, _)| dir.split('/').any(|seg| seg.ends_with("_test") && seg != "_test"))
}

fn check_rust_test_file(rel: &RepoPath, source: &str, diags: &mut Vec<Diagnostic>) {
  let Ok(parsed) = syn::parse_file(source) else {
    return;
  };
  let mut first_proptest_line: Option<usize> = None;
  check_rust_item_sequence(rel, &parsed.items, &mut first_proptest_line, diags);
}

fn check_rust_item_sequence(
  rel: &RepoPath,
  items: &[Item],
  first_proptest_line: &mut Option<usize>,
  diags: &mut Vec<Diagnostic>,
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
          diags.push(Diagnostic::error(
            rel,
            line,
            RULE_PROP_CASE_BOUND,
            format!(
              "Tier-1 `proptest!` block must configure `ProptestConfig::with_cases(1..={MAX_TIER1_PROPTEST_CASES})` (move heavy sweeps to `tests/it/` under `deep-tests`)."
            ),
          ));
        }
      }
      Item::Fn(item_fn) if has_rust_test_attr(&item_fn.attrs) => {
        if let Some(prop_line) = *first_proptest_line {
          let fn_line = item_fn.sig.ident.span().start().line;
          diags.push(Diagnostic::error(
            rel,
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
          check_rust_item_sequence(rel, inner_items, first_proptest_line, diags);
        }
      }
      _ => {}
    }
  }
}

fn is_proptest_macro(path: &SynPath) -> bool {
  path.segments.last().is_some_and(|seg| seg.ident == "proptest")
}

fn extract_proptest_cases(tokens: &TokenStream) -> Option<u32> {
  let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
  let mut idx = 0;
  while idx < trees.len() {
    match &trees[idx] {
      TokenTree::Ident(ident) if ident == "with_cases" => {
        if let Some(TokenTree::Group(grp)) = trees.get(idx + 1)
          && grp.delimiter() == Delimiter::Parenthesis
          && let Some(val) = parse_single_u32_group(&grp.stream())
        {
          return Some(val);
        }
      }
      TokenTree::Ident(ident) if ident == "cases" => {
        if trees.get(idx + 1).is_some_and(|tok| tok.to_string() == ":")
          && let Some(TokenTree::Literal(lit)) = trees.get(idx + 2)
          && let Some(val) = parse_clean_u32(&lit.to_string())
        {
          return Some(val);
        }
      }
      TokenTree::Group(grp) => {
        if let Some(found) = extract_proptest_cases(&grp.stream()) {
          return Some(found);
        }
      }
      _ => {}
    }
    idx += 1;
  }
  None
}

fn parse_single_u32_group(stream: &TokenStream) -> Option<u32> {
  let mut iter = stream.clone().into_iter();
  let first = iter.next()?;
  if iter.next().is_some() {
    return None;
  }
  if let TokenTree::Literal(lit) = first {
    return parse_clean_u32(&lit.to_string());
  }
  None
}

fn parse_clean_u32(raw: &str) -> Option<u32> {
  let digits: String =
    raw.trim_end_matches("u32").trim_end_matches("usize").chars().filter(|&c| c != '_').collect();
  digits.parse::<u32>().ok()
}

fn has_rust_test_attr(attrs: &[Attribute]) -> bool {
  attrs.iter().any(|attr| attr.path().segments.last().is_some_and(|seg| seg.ident == "test"))
}

#[derive(Default)]
struct FastCheckBindings {
  namespaces: BTreeSet<String>,
  direct_asserts: BTreeSet<String>,
}

fn check_ts_test_file(rel: &RepoPath, source: &str, diags: &mut Vec<Diagnostic>) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel.as_str()) else {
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
  let mut ctx = TsPropScanCtx { rel, source, bindings: &bindings, first_prop_it_line: None, diags };
  check_ts_test_statements(&parsed.program.body, &mut ctx);
}

fn collect_fast_check_bindings(stmts: &[Statement<'_>]) -> FastCheckBindings {
  let mut bindings = FastCheckBindings::default();
  for stmt in stmts {
    let Some(ModuleDeclaration::ImportDeclaration(imp)) = stmt.as_module_declaration() else {
      continue;
    };
    if imp.source.value != "fast-check" {
      continue;
    }
    let Some(specs) = &imp.specifiers else {
      continue;
    };
    for spec in specs {
      match spec {
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
          bindings.namespaces.insert(ns.local.name.as_str().to_owned());
        }
        ImportDeclarationSpecifier::ImportDefaultSpecifier(def) => {
          bindings.namespaces.insert(def.local.name.as_str().to_owned());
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

struct TsPropScanCtx<'b> {
  rel: &'b RepoPath,
  source: &'b str,
  bindings: &'b FastCheckBindings,
  first_prop_it_line: Option<usize>,
  diags: &'b mut Vec<Diagnostic>,
}

fn check_ts_test_statements(stmts: &[Statement<'_>], ctx: &mut TsPropScanCtx<'_>) {
  for stmt in stmts {
    if let Statement::ExpressionStatement(expr_stmt) = stmt
      && let Some(call) = unwrap_bdd_call(&expr_stmt.expression)
    {
      if is_bdd_callee(&call.callee, "describe")
        && let Some(body_stmts) = extract_callback_statements(call)
      {
        check_ts_test_statements(body_stmts, ctx);
        continue;
      }
      if is_bdd_callee(&call.callee, "it") || is_bdd_callee(&call.callee, "test") {
        let it_line =
          line_number_at_offset(ctx.source, usize::try_from(call.span.start).unwrap_or(0));
        let mut finder = FcAssertFinder {
          rel: ctx.rel,
          source: ctx.source,
          bindings: ctx.bindings,
          found_any: false,
          diags: ctx.diags,
        };
        finder.visit_call_expression(call);
        if finder.found_any {
          if ctx.first_prop_it_line.is_none() {
            ctx.first_prop_it_line = Some(it_line);
          }
        } else if let Some(prop_line) = ctx.first_prop_it_line {
          ctx.diags.push(Diagnostic::error(
            ctx.rel,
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
      rel: ctx.rel,
      source: ctx.source,
      bindings: ctx.bindings,
      found_any: false,
      diags: ctx.diags,
    };
    finder.visit_statement(stmt);
  }
}

fn unwrap_bdd_call<'a, 'b>(expr: &'b Expression<'a>) -> Option<&'b CallExpression<'a>> {
  match expr {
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
    let Some(expr) = arg.as_expression() else {
      continue;
    };
    match expr {
      Expression::ArrowFunctionExpression(arrow) => {
        if let ArrowFunctionBody::FunctionBody(body) = &arrow.body {
          return Some(&body.statements);
        }
      }
      Expression::FunctionExpression(func) => {
        if let Some(body) = &func.body {
          return Some(&body.statements);
        }
      }
      _ => {}
    }
  }
  None
}

struct FcAssertFinder<'b> {
  rel: &'b RepoPath,
  source: &'b str,
  bindings: &'b FastCheckBindings,
  found_any: bool,
  diags: &'b mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for FcAssertFinder<'_> {
  fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
    if is_fc_assert_callee(&call.callee, self.bindings) {
      self.found_any = true;
      if !has_valid_num_runs_arg(call) {
        let line =
          line_number_at_offset(self.source, usize::try_from(call.span.start).unwrap_or(0));
        self.diags.push(Diagnostic::error(
          self.rel,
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
          Expression::Identifier(obj) if bindings.namespaces.contains(obj.name.as_str())
        )
    }
    _ => false,
  }
}

fn has_valid_num_runs_arg(call: &CallExpression<'_>) -> bool {
  let Some(second_expr) = call.arguments.get(1).and_then(Argument::as_expression) else {
    return false;
  };
  let Some(obj) = unwrap_object_expr(second_expr) else {
    return false;
  };
  for prop_kind in &obj.properties {
    if let ObjectPropertyKind::ObjectProperty(prop) = prop_kind
      && is_num_runs_key(&prop.key)
      && let Expression::NumericLiteral(num) = &prop.value
    {
      let val = num.value;
      return val.is_finite()
        && val.floor().to_bits() == val.to_bits()
        && val >= 1.0
        && val <= f64::from(MAX_TIER1_FC_RUNS);
    }
  }
  false
}

fn unwrap_object_expr<'a, 'b>(
  expr: &'b Expression<'a>,
) -> Option<&'b oxc_ast::ast::ObjectExpression<'a>> {
  match expr {
    Expression::ObjectExpression(obj) => Some(obj),
    Expression::ParenthesizedExpression(paren) => unwrap_object_expr(&paren.expression),
    Expression::TSAsExpression(ts_as) => unwrap_object_expr(&ts_as.expression),
    Expression::TSSatisfiesExpression(ts_sat) => unwrap_object_expr(&ts_sat.expression),
    _ => None,
  }
}

fn is_num_runs_key(key: &PropertyKey<'_>) -> bool {
  key.static_name().is_some_and(|name| name.as_str() == Some("numRuns"))
}

#[cfg(test)]
#[path = "prop_tests_test.rs"]
mod tests;
