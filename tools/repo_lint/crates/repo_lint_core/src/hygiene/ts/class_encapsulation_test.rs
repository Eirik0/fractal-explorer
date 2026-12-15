use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check;
use crate::diagnostics::Diagnostic;

fn run_rule(src: &str) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, src, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diags = Vec::new();
  check("src/demo.ts", src, &parsed.program, &mut diags);
  diags
}

#[test]
fn accepts_four_band_private_fields_arrow_forwarder_and_private_ctor_factory() {
  let src = "\
export class Controller {
  public readonly id: string;
  readonly #ctx: number;
  readonly #onTick = (): void => {
    this.#render();
  };
  public count: number = 0;
  #pending: boolean = false;

  public static create(): Controller {
    return new Controller('a', 1);
  }

  private constructor(id: string, ctx: number) {
    this.id = id;
    this.#ctx = ctx;
  }

  public start(): void {
    this.#onTick();
  }

  #render(): void {
    this.#pending = this.#ctx > 0;
  }
}
";
  assert_eq!(run_rule(src).len(), 0);
}

#[test]
fn rejects_ts_private_protected_param_props_static_state_and_bad_callable_fields() {
  let src = "\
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
  let diags = run_rule(src);
  assert!(diags.iter().all(|d| d.rule == "ts-class-encapsulation" && d.span.is_some()));
  assert!(diags.iter().any(|d| d.message.contains("Static field")));
  assert!(diags.iter().any(|d| d.message.contains("static {}")));
  assert!(diags.iter().any(|d| d.message.contains("'private' modifier")));
  assert!(diags.iter().any(|d| d.message.contains("'protected' modifier")));
  assert!(diags.iter().any(|d| d.message.contains("single-statement forwarder")));
  assert!(diags.iter().any(|d| d.message.contains("parameter properties")));
}

#[test]
fn rejects_field_band_and_method_band_inversions() {
  let src = "\
export class Inverted {
  #privMut = 1;
  public pubMut = 2;
  readonly #privRo = 3;
  public readonly pubRo = 4;

  public first(): void {}
  constructor() {}
  #after = 5;
}
";
  let diags = run_rule(src);
  assert!(diags.iter().any(|d| d.message.contains("Public mutable field")));
  assert!(diags.iter().any(|d| d.message.contains("Readonly field")));
  assert!(diags.iter().any(|d| d.message.contains("Method 'constructor' is out of order")));
  assert!(diags.iter().any(|d| d.message.contains("above constructor()")));
}
