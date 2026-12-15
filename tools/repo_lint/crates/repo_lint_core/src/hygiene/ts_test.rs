use super::{check_ts_hygiene, is_allowed_ts_boundary_suppression};
use crate::config::RepoLintConfig;

#[test]
fn validates_narrow_boundary_directive_and_flags_named_vs_positional_homogeneous_tuples() {
  assert!(is_allowed_ts_boundary_suppression(
    "// oxlint-disable-next-line typescript/no-unsafe-type-assertion -- narrow wire boundary"
  ));
  assert!(!is_allowed_ts_boundary_suppression(
    "// oxlint-disable-next-line typescript/no-explicit-any -- wrong rule"
  ));

  let src = r"
export function namedTuple(): [x: number, y: number] {
  return [1, 2];
}

export function positionalTuple(): [number, number] {
  return [1, 2];
}
";
  let mut diags = Vec::new();
  check_ts_hygiene("web-ui/src/coords.ts", src, &RepoLintConfig::default(), &mut diags);
  assert_eq!(diags.len(), 1, "{diags:?}");
  assert_eq!(diags[0].rule, "ts-no-homogeneous-tuple");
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
  let mut valid_diags = Vec::new();
  check_ts_hygiene("web-ui/src/overlay.ts", valid, &RepoLintConfig::default(), &mut valid_diags);
  assert!(valid_diags.is_empty(), "{valid_diags:?}");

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
  let mut bad_diags = Vec::new();
  check_ts_hygiene("web-ui/src/bad.ts", invalid, &RepoLintConfig::default(), &mut bad_diags);
  assert_eq!(
    bad_diags.iter().filter(|d| d.rule == "no-ambiguous-bool-params").count(),
    3,
    "{bad_diags:?}"
  );
  assert_eq!(
    bad_diags.iter().filter(|d| d.rule == "no-nested-named-fns").count(),
    2,
    "{bad_diags:?}"
  );

  let mut test_diags = Vec::new();
  check_ts_hygiene("web-ui/src/bad_test.ts", invalid, &RepoLintConfig::default(), &mut test_diags);
  assert!(test_diags.is_empty(), "{test_diags:?}");
}

#[test]
fn scopes_config_test_and_api_contract_ts_ast_rules_accurately() {
  let cfg_src = "export default { drop_console: true, pure_funcs: ['assert'] };\n";
  let mut cfg_diags = Vec::new();
  check_ts_hygiene("ui/tool.config.ts", cfg_src, &RepoLintConfig::default(), &mut cfg_diags);
  assert_eq!(cfg_diags.len(), 0, "{cfg_diags:?}");

  let test_src = "\
import assert from 'node:assert/strict';

export function runCheck(): void {
  assert(computeValue() === 1);
  JSON.stringify({ ok: true });
}
";
  let mut test_diags = Vec::new();
  check_ts_hygiene("ui/src/demo_test.ts", test_src, &RepoLintConfig::default(), &mut test_diags);
  assert_eq!(test_diags.len(), 0, "{test_diags:?}");

  let bad_api = "export interface Payload {\n  count: number;\n}\n";
  let mut api_diags = Vec::new();
  check_ts_hygiene("ui/src/wire_api.ts", bad_api, &RepoLintConfig::default(), &mut api_diags);
  assert!(api_diags.iter().any(|d| d.rule == "ts-pure-api-contract"), "{api_diags:?}");
}
