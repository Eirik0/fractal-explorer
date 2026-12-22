use std::collections::{BTreeMap, BTreeSet};

use super::{
  STALE_WAIVER_RULE,
  filter_and_check_waivers,
  filter_file_waivers,
  load_waivers_from_vfs,
  parse_waiver_set,
  parse_waivers,
};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::vfs::RepoVfs;

#[test]
fn waiver_filter_parses_entries_and_detects_stale_rules() {
  let mut waivers = BTreeMap::new();
  waivers.insert(
    RepoPath::new("src/a.rs"),
    BTreeSet::from(["rust-public-first".to_owned(), "unused-rule".to_owned()]),
  );
  waivers.insert(RepoPath::new("src/BadDir"), BTreeSet::from(["dir-naming".to_owned()]));
  let waivers_path = RepoPath::new("tarski_waivers.toml");
  let raw = vec![
    Diagnostic::error(&RepoPath::new("src/a.rs"), 10, "rust-public-first", "waived"),
    Diagnostic::error(&RepoPath::new("src/b.rs"), 4, "rust-derive-sorted", "active"),
    Diagnostic::error(&RepoPath::new("src/BadDir/file.rs"), 1, "dir-naming", "waived via target")
      .with_waiver_target(&RepoPath::new("src/BadDir/")),
  ];
  let active = filter_and_check_waivers(raw.clone(), &waivers, &waivers_path);
  assert_eq!(active.len(), 2, "{active:?}");
  assert_eq!(active[0].rule, STALE_WAIVER_RULE);
  assert_eq!(active[0].file.as_str(), "src/a.rs");
  assert!(active[0].message.contains("Stale waiver entry 'unused-rule'"), "{active:?}");
  assert_eq!(active[1].rule, "rust-derive-sorted");

  let file_filtered = filter_file_waivers(raw, &waivers);
  assert_eq!(file_filtered.len(), 1);
  assert_eq!(file_filtered[0].rule, "rust-derive-sorted");

  let toml_waivers = "\
[entries]
\"src/a.rs\" = [\"rust-public-first\", \"py-public-first\", \"prop-case-bound\"]
\"tools/b.py\" = [\"py-call-stepdown\", \"prop-case-bound\", \"file-budget\"]
";
  let parsed = parse_waivers(toml_waivers, &waivers_path).expect("toml waivers");
  assert_eq!(
    parsed,
    BTreeMap::from([
      (
        RepoPath::new("src/a.rs"),
        BTreeSet::from([
          "prop-case-bound".to_owned(),
          "py-public-first".to_owned(),
          "rust-public-first".to_owned()
        ])
      ),
      (
        RepoPath::new("tools/b.py"),
        BTreeSet::from([
          "file-budget".to_owned(),
          "prop-case-bound".to_owned(),
          "py-call-stepdown".to_owned()
        ])
      ),
    ])
  );
  let all = parse_waiver_set(toml_waivers, &waivers_path).expect("toml set");
  assert_eq!(all.len(), 6);
  assert!(all.contains(&(RepoPath::new("tools/b.py"), "py-call-stepdown".to_owned())));
  assert!(all.contains(&(RepoPath::new("tools/b.py"), "prop-case-bound".to_owned())));

  let vfs = RepoVfs::from_utf8_memory([("tarski_waivers.toml", toml_waivers)]);
  assert_eq!(load_waivers_from_vfs(&vfs, &waivers_path).expect("vfs waivers"), parsed);
  assert!(
    load_waivers_from_vfs(&vfs, &RepoPath::new("missing_waivers.toml"))
      .expect("missing waivers")
      .is_empty()
  );

  let bad_waivers = "[entries]\n\"../escape.rs\" = [\"comment-hygiene\"]\n";
  parse_waivers(bad_waivers, &waivers_path).unwrap_err();
  parse_waiver_set(bad_waivers, &waivers_path).unwrap_err();
}
