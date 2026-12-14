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
