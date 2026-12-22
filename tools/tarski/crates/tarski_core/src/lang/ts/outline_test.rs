use std::collections::BTreeSet;

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check_ts_outline;
use crate::diagnostics::{Diagnostic, RepoPath};

fn run_outline(rel: &str, src: &str) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, src, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diags = Vec::new();
  check_ts_outline(&RepoPath::new(rel), src, &parsed.program, &mut diags);
  diags
}

#[test]
fn accepts_tdz_eager_helpers_visitor_objects_and_hash_private_stepdown() {
  let valid = r#"
import { type Foo } from "./foo.ts";

interface LocalSpec {
  readonly label: Foo;
}

function buildDefaultTable(): number {
  return 42;
}

const EAGER_TABLE = buildDefaultTable();

export const customRule = {
  create(): Record<string, () => number> {
    return {
      Program(): number {
        return callTimeHelper() + EAGER_TABLE;
      },
    };
  },
};

export class Controller {
  readonly #label: LocalSpec;

  constructor(spec: LocalSpec) {
    this.#label = spec;
  }

  public start(): number {
    return this.#stepOne();
  }

  #stepOne(): number {
    return this.#stepTwo() + String(this.#label.label).length;
  }

  #stepTwo(): number {
    return callTimeHelper();
  }
}

function callTimeHelper(): number {
  return leafHelper();
}

function leafHelper(): number {
  return 1;
}
"#;
  let diags = run_outline("src/controller.ts", valid);
  assert!(diags.is_empty(), "unexpected TS outline diagnostics: {diags:?}");
}

#[test]
fn flags_late_imports_call_time_helper_above_export_and_inverted_stepdown() {
  let bad = r#"
function earlyHelper(): number {
  return 1;
}

import { type Late } from "./late.ts";

export function secondExport(x: Late): number {
  return Number(Boolean(x)) + earlyHelper();
}

export function firstExport(x: Late): number {
  return secondExport(x);
}
"#;
  let diags = run_outline("src/bad.ts", bad);
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("ts-import-band"));
  assert!(rules.contains("ts-public-first"));
  assert!(rules.contains("ts-call-stepdown"));
  assert!(diags.iter().all(|d| d.span.is_some()), "{diags:?}");

  let bad_export_const_only = r"
function earlyVisitorHelper(): number {
  return 1;
}

export const standaloneRule = {
  create(): Record<string, () => number> {
    return { Program: () => earlyVisitorHelper() };
  },
};
";
  let const_diags = run_outline("src/rule.ts", bad_export_const_only);
  assert!(const_diags.iter().any(|d| d.rule == "ts-public-first"));

  let bad_lambda_stepdown = r"
const earlyLambdaHelper = (): number => 1;

export const secondLambdaExport = (): number => earlyLambdaHelper();

export const firstLambdaExport = (): number => secondLambdaExport();
";
  let lambda_diags = run_outline("src/lambdas.ts", bad_lambda_stepdown);
  let lambda_rules: BTreeSet<&str> = lambda_diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(lambda_rules.contains("ts-public-first"));
  assert!(lambda_rules.contains("ts-call-stepdown"));
}

#[test]
fn enforces_ts_constructor_first_and_constructor_into_private_stepdown() {
  let valid_cls = r"
export class Token {
  readonly #raw: string;

  public static mint(raw: string): Token {
    return new Token(raw);
  }

  private constructor(raw: string) {
    this.#raw = raw;
    this.#boot();
  }

  public value(): string {
    return this.#raw;
  }

  #boot(): void {
    this.#finishBoot();
  }

  #finishBoot(): void {}
}
";
  let ok_diags = run_outline("src/token.ts", valid_cls);
  assert!(ok_diags.is_empty(), "expected clean class outline: {ok_diags:?}");

  let bad_cls = r"
export class BadClass {
  #earlyInit(): void {}

  constructor() {
    this.#earlyInit();
  }

  public static lateFactory(): BadClass {
    return new BadClass();
  }
}

export function buildNested(): unknown {
  class NestedBad {
    #priv(): void {}

    public pubAfterPriv(): void {}
  }

  return new NestedBad();
}
";
  let bad_diags = run_outline("src/bad_class.ts", bad_cls);
  let rules: BTreeSet<&str> = bad_diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("ts-constructor-first"), "{bad_diags:?}");
  assert!(rules.contains("ts-public-first"), "{bad_diags:?}");
  assert!(rules.contains("ts-call-stepdown"), "{bad_diags:?}");
  assert!(bad_diags.iter().all(|d| d.span.is_some()), "{bad_diags:?}");
}
