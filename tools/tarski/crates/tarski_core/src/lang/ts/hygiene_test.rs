use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::{TsHygieneScope, check_ts_ast_hygiene, is_allowed_ts_boundary_suppression};
use crate::config::TarskiConfig;
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::comments::{is_test_like_path, is_test_suite_path};

fn run_hygiene(path: &str, source: &str) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diagnostics = Vec::new();
  check_ts_ast_hygiene(
    (&RepoPath::new(path), source),
    &parsed.program,
    &TarskiConfig::default(),
    TsHygieneScope { is_test: is_test_like_path(path), is_test_suite: is_test_suite_path(path) },
    &mut diagnostics,
  );
  diagnostics
}

#[test]
fn validates_narrow_boundary_directive_and_flags_named_vs_positional_homogeneous_tuples() {
  assert!(is_allowed_ts_boundary_suppression(
    "// oxlint-disable-next-line typescript/no-unsafe-type-assertion -- narrow wire boundary"
  ));
  assert!(!is_allowed_ts_boundary_suppression(
    "// oxlint-disable-next-line typescript/no-explicit-any -- wrong rule"
  ));

  let source = r"
export function namedTuple(): [x: number, y: number] {
  return [1, 2];
}

export function positionalTuple(): [number, number] {
  return [1, 2];
}
";
  let diagnostics = run_hygiene("web-ui/src/coords.ts", source);
  assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
  assert_eq!(diagnostics[0].rule, "ts-no-homogeneous-tuple");
}

#[test]
fn enforces_ts_bool_params_and_flat_named_fns_while_allowing_private_and_test_helpers() {
  let valid = r"
export interface Flags {
  readonly render: boolean;
  readonly split: boolean;
}

export class Overlay {
  setFlags(flags: Flags, force: boolean): void {
    const items = [1, 2].map((x) => x + Number(force) + Number(flags.render));
    this.#apply(flags.render, items.length > 0);
  }

  #apply(a: boolean, b: boolean): void {
    void a;
    void b;
  }
}

function modulePrivate(a: boolean, b: boolean): boolean {
  return a && b;
}

export const useFlags = (flags: Flags): boolean => modulePrivate(flags.render, flags.split);
";
  let valid_diagnostics = run_hygiene("web-ui/src/overlay.ts", valid);
  assert!(valid_diagnostics.is_empty(), "{valid_diagnostics:?}");

  let invalid = r"
export function setModes(fast: boolean, strict: boolean): void {
  function nestedHelper(): number {
    return 1;
  }

  void nestedHelper();
  void fast;
  void strict;
}

export const toggleAll = (a: boolean, b = false): void => {
  const f = function innerNamed(): void {};

  f();
  void a;
  void b;
};

export class Controller {
  update(render: boolean, split: boolean): void {
    void render;
    void split;
  }
}
";
  let bad_diagnostics = run_hygiene("web-ui/src/bad.ts", invalid);
  assert_eq!(
    bad_diagnostics.iter().filter(|d| d.rule == "no-ambiguous-bool-params").count(),
    3,
    "{bad_diagnostics:?}"
  );
  assert_eq!(
    bad_diagnostics.iter().filter(|d| d.rule == "no-nested-named-fns").count(),
    2,
    "{bad_diagnostics:?}"
  );

  let test_diagnostics = run_hygiene("web-ui/src/bad_test.ts", invalid);
  assert!(test_diagnostics.is_empty(), "{test_diagnostics:?}");
}
