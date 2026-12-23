use super::{StepdownNode, check_tiered_call_dag_stepdown};
use crate::diagnostics::{ByteSpan, RepoPath};

#[test]
fn condenses_sccs_and_preserves_overload_last_index_in_shared_stepdown() {
  let nodes = [
    StepdownNode { name: "overloaded", tier: 0u8, line: 10, span: None, body: &[][..] },
    StepdownNode { name: "overloaded", tier: 0u8, line: 12, span: None, body: &["helper"][..] },
    StepdownNode { name: "helper", tier: 0u8, line: 20, span: None, body: &["helper"][..] },
    StepdownNode { name: "even", tier: 1u8, line: 30, span: None, body: &["odd"][..] },
    StepdownNode {
      name: "odd",
      tier: 1u8,
      line: 40,
      span: None,
      body: &["even", "late_caller"][..],
    },
    StepdownNode { name: "late_caller", tier: 1u8, line: 50, span: None, body: &[][..] },
    StepdownNode {
      name: "bottom_caller",
      tier: 1u8,
      line: 60,
      span: Some(ByteSpan::new(100, 113)),
      body: &["late_caller"][..],
    },
  ];
  let mut diagnostics = Vec::new();
  check_tiered_call_dag_stepdown(
    &RepoPath::new("src/sample.ts"),
    "ts-call-stepdown",
    &nodes,
    |callees, tier_names| {
      callees.iter().copied().filter(|name| tier_names.contains(name)).map(str::to_owned).collect()
    },
    &mut diagnostics,
  );

  assert_eq!(diagnostics.len(), 1);
  assert_eq!(diagnostics[0].rule, "ts-call-stepdown");
  assert_eq!(diagnostics[0].line, 60);
  assert_eq!(diagnostics[0].span, Some(ByteSpan::new(100, 113)));
  assert!(diagnostics[0].message.contains("bottom_caller"));
  assert!(diagnostics[0].message.contains("late_caller"));
}
