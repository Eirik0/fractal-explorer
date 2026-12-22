//! Shared `Ord`-tiered Call-DAG Stepdown SCC condensation and diagnostic emitter.

use std::collections::{BTreeMap, BTreeSet};

use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};
use crate::tarjan::condense_sccs;

pub(crate) struct StepdownNode<'a, T, B> {
  pub(crate) name: &'a str,
  pub(crate) tier: T,
  pub(crate) line: usize,
  pub(crate) span: Option<ByteSpan>,
  pub(crate) body: B,
}

pub(crate) fn check_tiered_call_dag_stepdown<T, B, F>(
  rel: &RepoPath,
  rule_id: &str,
  nodes: &[StepdownNode<'_, T, B>],
  mut collect_callees: F,
  diags: &mut Vec<Diagnostic>,
) where
  T: Copy + Eq + Ord,
  B: Copy,
  F: FnMut(B, &BTreeSet<&str>) -> BTreeSet<String>,
{
  let tiers: BTreeSet<T> = nodes.iter().map(|node| node.tier).collect();
  for tier in tiers {
    let group: Vec<&StepdownNode<'_, T, B>> =
      nodes.iter().filter(|node| node.tier == tier).collect();
    if group.len() < 2 {
      continue;
    }
    check_single_tier_stepdown(rel, rule_id, &group, &mut collect_callees, diags);
  }
}

fn check_single_tier_stepdown<T, B, F>(
  rel: &RepoPath,
  rule_id: &str,
  group: &[&StepdownNode<'_, T, B>],
  collect_callees: &mut F,
  diags: &mut Vec<Diagnostic>,
) where
  B: Copy,
  F: FnMut(B, &BTreeSet<&str>) -> BTreeSet<String>,
{
  let index_by_name: BTreeMap<&str, usize> =
    group.iter().enumerate().map(|(idx, node)| (node.name, idx)).collect();
  let tier_names: BTreeSet<&str> = index_by_name.keys().copied().collect();
  let mut edges = vec![BTreeSet::new(); group.len()];
  for (caller_idx, node) in group.iter().enumerate() {
    for callee in collect_callees(node.body, &tier_names) {
      if let Some(&callee_idx) = index_by_name.get(callee.as_str())
        && callee_idx != caller_idx
      {
        edges[caller_idx].insert(callee_idx);
      }
    }
  }

  let sccs = condense_sccs(group.len(), &edges);
  for (from_idx, targets) in edges.iter().enumerate() {
    for &to_idx in targets {
      if sccs[from_idx] != sccs[to_idx] && from_idx > to_idx {
        let source_fn = group[from_idx];
        let target_fn = group[to_idx];
        let msg = format!(
          "Caller '{}' (line {}) must precede same-tier helper '{}' (line {}).",
          source_fn.name, source_fn.line, target_fn.name, target_fn.line
        );
        let diag = Diagnostic::error(rel, source_fn.line, rule_id, msg);
        diags.push(match source_fn.span {
          Some(span) => diag.with_span(span),
          None => diag,
        });
      }
    }
  }
}

#[cfg(test)]
#[path = "stepdown_test.rs"]
mod tests;
