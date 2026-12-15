use super::{StepdownNode, check_tiered_call_dag_stepdown};

#[test]
fn condenses_sccs_and_preserves_overload_last_index_in_shared_stepdown() {
  let nodes = [
    StepdownNode { name: "overloaded", tier: 0u8, line: 10, body: &[][..] },
    StepdownNode { name: "overloaded", tier: 0u8, line: 12, body: &["helper"][..] },
    StepdownNode { name: "helper", tier: 0u8, line: 20, body: &["helper"][..] },
    StepdownNode { name: "even", tier: 1u8, line: 30, body: &["odd"][..] },
    StepdownNode { name: "odd", tier: 1u8, line: 40, body: &["even", "late_caller"][..] },
    StepdownNode { name: "late_caller", tier: 1u8, line: 50, body: &[][..] },
    StepdownNode { name: "bottom_caller", tier: 1u8, line: 60, body: &["late_caller"][..] },
  ];
  let mut diags = Vec::new();
  check_tiered_call_dag_stepdown(
    "src/sample.ts",
    "ts-call-stepdown",
    &nodes,
    |callees, tier_names| {
      callees.iter().copied().filter(|name| tier_names.contains(name)).map(str::to_owned).collect()
    },
    &mut diags,
  );

  assert_eq!(diags.len(), 1);
  assert_eq!(diags[0].rule, "ts-call-stepdown");
  assert_eq!(diags[0].line, 60);
  assert!(diags[0].message.contains("bottom_caller"));
  assert!(diags[0].message.contains("late_caller"));
}
