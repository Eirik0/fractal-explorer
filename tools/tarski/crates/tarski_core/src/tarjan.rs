//! Tarjan strongly connected components (SCCs) for Call-DAG Stepdown and module cycle detection.

use std::collections::{BTreeMap, BTreeSet};

use crate::diagnostics::RepoPath;

#[must_use]
pub(crate) fn find_cycles(
  nodes: &[String],
  edges: &BTreeMap<String, BTreeSet<String>>,
) -> Vec<Vec<String>> {
  let index_by_name: BTreeMap<&str, usize> =
    nodes.iter().enumerate().map(|(idx, name)| (name.as_str(), idx)).collect();
  let mut indexed_edges = vec![BTreeSet::new(); nodes.len()];
  for (from, targets) in edges {
    if let Some(&from_idx) = index_by_name.get(from.as_str()) {
      for to in targets {
        if let Some(&to_idx) = index_by_name.get(to.as_str()) {
          indexed_edges[from_idx].insert(to_idx);
        }
      }
    }
  }

  let comp_of = condense_sccs(nodes.len(), &indexed_edges);
  let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
  for (node_idx, &comp_id) in comp_of.iter().enumerate() {
    groups.entry(comp_id).or_default().push(node_idx);
  }

  let mut cycles = Vec::new();
  for members in groups.into_values() {
    let has_self_loop = members.len() == 1 && indexed_edges[members[0]].contains(&members[0]);
    if members.len() > 1 || has_self_loop {
      let mut names: Vec<String> = members.into_iter().map(|idx| nodes[idx].clone()).collect();
      names.sort();
      cycles.push(names);
    }
  }
  cycles.sort();
  cycles
}

#[must_use]
pub(crate) fn condense_sccs(node_count: usize, edges: &[BTreeSet<usize>]) -> Vec<usize> {
  let mut state = TarjanState::new(node_count);
  for node in 0..node_count {
    if state.indices[node].is_none() {
      strongconnect(node, edges, &mut state);
    }
  }
  state.component_of
}

pub(crate) fn insert_undirected_pair(
  pairs: &mut BTreeSet<(RepoPath, RepoPath)>,
  left: &RepoPath,
  right: &RepoPath,
) {
  if left != right {
    if left < right {
      pairs.insert((left.clone(), right.clone()));
    } else {
      pairs.insert((right.clone(), left.clone()));
    }
  }
}

struct TarjanState {
  next_index: usize,
  next_comp: usize,
  indices: Vec<Option<usize>>,
  lowlink: Vec<usize>,
  stack: Vec<usize>,
  on_stack: Vec<bool>,
  component_of: Vec<usize>,
}

impl TarjanState {
  fn new(node_count: usize) -> Self {
    Self {
      next_index: 0,
      next_comp: 0,
      indices: vec![None; node_count],
      lowlink: vec![0; node_count],
      stack: Vec::with_capacity(node_count),
      on_stack: vec![false; node_count],
      component_of: vec![0; node_count],
    }
  }
}

fn strongconnect(node: usize, edges: &[BTreeSet<usize>], state: &mut TarjanState) {
  let start_idx = state.next_index;
  state.indices[node] = Some(start_idx);
  state.lowlink[node] = start_idx;
  state.next_index += 1;
  state.stack.push(node);
  state.on_stack[node] = true;

  for &successor in &edges[node] {
    if let Some(successor_idx) = state.indices[successor] {
      if state.on_stack[successor] {
        state.lowlink[node] = state.lowlink[node].min(successor_idx);
      }
    } else {
      strongconnect(successor, edges, state);
      state.lowlink[node] = state.lowlink[node].min(state.lowlink[successor]);
    }
  }

  if state.lowlink[node] == start_idx {
    let comp_id = state.next_comp;
    state.next_comp += 1;
    while let Some(member) = state.stack.pop() {
      state.on_stack[member] = false;
      state.component_of[member] = comp_id;
      if member == node {
        break;
      }
    }
  }
}

#[cfg(test)]
#[path = "tarjan_test.rs"]
mod tests;
