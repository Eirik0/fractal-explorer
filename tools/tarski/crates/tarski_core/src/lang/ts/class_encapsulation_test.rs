use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check;
use crate::diagnostics::{Diagnostic, RepoPath};

fn run_rule(source: &str) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diagnostics = Vec::new();
  check(&RepoPath::new("src/demo.ts"), source, &parsed.program, &mut diagnostics);
  diagnostics
}

#[test]
fn accepts_four_band_private_fields_arrow_forwarder_and_private_ctor_factory() {
  let source = "\
export class Controller {
  public readonly id: string;
  readonly #context: number;
  readonly #onTick = (): void => {
    this.#render();
  };
  public count: number = 0;
  #pending: boolean = false;

  public static create(): Controller {
    return new Controller('a', 1);
  }

  private constructor(id: string, context: number) {
    this.id = id;
    this.#context = context;
  }

  public start(): void {
    this.#onTick();
  }

  #render(): void {
    this.#pending = this.#context > 0;
  }
}
";
  assert_eq!(run_rule(source).len(), 0);
}

#[test]
fn rejects_ts_private_protected_param_properties_static_state_and_bad_callable_fields() {
  let source = "\
export class Bad {
  static shared = 1;
  static { console.log(1); }
  private secret: number = 0;
  protected other: number = 1;
  readonly #multi = (): void => {
    const a = 1;
    this.#run(a);
  };
  readonly #fnExpr = function (): void {};

  constructor(public readonly injected: number) {}

  #run(_a: number): void {}
}
";
  let diagnostics = run_rule(source);
  assert!(diagnostics.iter().all(|d| d.rule == "ts-class-encapsulation" && d.span.is_some()));
  assert!(diagnostics.iter().any(|d| d.message.contains("Static field")));
  assert!(diagnostics.iter().any(|d| d.message.contains("static {}")));
  assert!(diagnostics.iter().any(|d| d.message.contains("'private' modifier")));
  assert!(diagnostics.iter().any(|d| d.message.contains("'protected' modifier")));
  assert!(diagnostics.iter().any(|d| d.message.contains("single-statement forwarder")));
  assert!(diagnostics.iter().any(|d| d.message.contains("parameter properties")));
}

#[test]
fn rejects_field_band_inversions_and_fields_after_methods() {
  let source = "\
export class Inverted {
  #privMut = 1;
  public pubMut = 2;
  readonly #privRo = 3;
  public readonly pubRo = 4;

  constructor() {}
  #after = 5;
}
";
  let diagnostics = run_rule(source);
  assert!(diagnostics.iter().any(|d| d.message.contains("Public mutable field")));
  assert!(diagnostics.iter().any(|d| d.message.contains("Readonly field")));
  assert!(diagnostics.iter().any(|d| d.message.contains("above constructor()")));
}
