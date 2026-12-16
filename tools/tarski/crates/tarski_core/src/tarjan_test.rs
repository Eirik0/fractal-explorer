use std::collections::{BTreeMap, BTreeSet};

use super::{condense_sccs, find_cycles};

#[test]
fn condenses_mutual_recursion_and_reports_only_genuine_cycles() {
  let edges =
    vec![BTreeSet::from([1]), BTreeSet::from([2]), BTreeSet::from([1, 3]), BTreeSet::new()];
  let sccs = condense_sccs(4, &edges);
  assert_eq!(sccs[1], sccs[2]);
  assert_ne!(sccs[0], sccs[1]);
  assert_ne!(sccs[1], sccs[3]);

  let nodes = vec!["root".to_owned(), "even".to_owned(), "odd".to_owned(), "leaf".to_owned()];
  let mut named_edges = BTreeMap::new();
  named_edges.insert("root".to_owned(), BTreeSet::from(["even".to_owned()]));
  named_edges.insert("even".to_owned(), BTreeSet::from(["odd".to_owned()]));
  named_edges.insert("odd".to_owned(), BTreeSet::from(["even".to_owned(), "leaf".to_owned()]));
  let cycles = find_cycles(&nodes, &named_edges);
  assert_eq!(cycles, vec![vec!["even".to_owned(), "odd".to_owned()]]);
}
