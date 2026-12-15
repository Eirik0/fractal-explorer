use std::collections::BTreeSet;

use super::check_ts_outline;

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
  let mut diags = Vec::new();
  check_ts_outline("src/controller.ts", valid, &mut diags);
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
  let mut diags = Vec::new();
  check_ts_outline("src/bad.ts", bad, &mut diags);
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("ts-import-band"));
  assert!(rules.contains("ts-public-first"));
  assert!(rules.contains("ts-call-stepdown"));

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
  let mut const_diags = Vec::new();
  check_ts_outline("src/rule.ts", bad_export_const_only, &mut const_diags);
  assert!(const_diags.iter().any(|d| d.rule == "ts-public-first"));

  let bad_lambda_stepdown = r"
const earlyLambdaHelper = (): number => 1;

export const secondLambdaExport = (): number => earlyLambdaHelper();

export const firstLambdaExport = (): number => secondLambdaExport();
";
  let mut lambda_diags = Vec::new();
  check_ts_outline("src/lambdas.ts", bad_lambda_stepdown, &mut lambda_diags);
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
  let mut ok_diags = Vec::new();
  check_ts_outline("src/token.ts", valid_cls, &mut ok_diags);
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
";
  let mut bad_diags = Vec::new();
  check_ts_outline("src/bad_class.ts", bad_cls, &mut bad_diags);
  let rules: BTreeSet<&str> = bad_diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("ts-constructor-first"), "{bad_diags:?}");
  assert!(rules.contains("ts-call-stepdown"), "{bad_diags:?}");
}
