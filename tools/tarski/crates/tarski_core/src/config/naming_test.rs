use super::super::parse_config;
use crate::diagnostics::{RepoPath, TarskiError};

const BASE_POLICY: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
waivers_path = \"tarski_waivers.toml\"
";

#[test]
fn parses_root_naming_and_monotonic_scoped_overlays() {
  let policy = format!(
    "{BASE_POLICY}{}",
    concat!(
      "\n[naming]\n",
      "allowed_compounds = [\"cfg_test\", \"tmp_path\"]\n",
      "allowed_directories = [\"docs\", \"src\"]\n\n",
      "[naming.banned_subwords]\n",
      "buf = \"buffer\"\n",
      "directory = \"dir\"\n",
      "ws = [\"websocket\", \"whitespace\", \"workspace\"]\n",
    )
  );
  let project = "\
[[naming.scoped]]
banned_subwords = { dir = \"direction\", directory = \"direction\" }
exclude_paths = [\"**/build.config.ts\"]
paths = [\"crates/core/**\"]
";
  let project_path = RepoPath::new("project.toml");
  let config = parse_config(&policy, Some((&project_path, project))).unwrap();

  assert_eq!(config.naming.allowed_compounds, vec![vec!["cfg", "test"], vec!["tmp", "path"]]);
  assert_eq!(
    config.naming.allowed_directories.iter().map(String::as_str).collect::<Vec<_>>(),
    vec!["docs", "src"]
  );
  assert_eq!(
    config.naming.banned_subwords.get("buf").unwrap().iter().collect::<Vec<_>>(),
    vec!["buffer"]
  );
  assert_eq!(
    config.naming.banned_subwords.get("ws").unwrap().iter().collect::<Vec<_>>(),
    vec!["websocket", "whitespace", "workspace"]
  );
  assert_eq!(config.naming.scoped.len(), 1);
  assert_eq!(config.naming.scoped[0].paths, vec!["crates/core/**"]);
  assert_eq!(config.naming.scoped[0].exclude_paths, vec!["**/build.config.ts"]);
  assert_eq!(
    config.naming.scoped[0].banned_subwords.get("dir").unwrap().iter().collect::<Vec<_>>(),
    vec!["direction"]
  );
}

#[test]
fn rejects_empty_hints_bad_keys_single_item_arrays_and_invalid_scoped_rules() {
  let invalid_policies = [
    concat!("[naming]\n", "allowed_compounds = [\"   \"]\n"),
    concat!("[naming]\n", "allowed_compounds = [\"cfg\"]\n"),
    concat!("[naming]\n", "allowed_compounds = [\"__ws__\"]\n"),
    concat!("[naming]\n", "allowed_compounds = [\"cfg_test\", \"cfgTest\"]\n"),
    concat!("[naming]\n", "allowed_directories = [\"   \"]\n"),
    concat!("[naming]\n", "allowed_directories = [\"crates/src\"]\n"),
    concat!("[naming]\n", "allowed_directories = [\".github\"]\n"),
    concat!("[naming]\n", "allowed_directories = [\"Src\"]\n"),
    concat!("[naming]\n", "allowed_directories = [\"src\", \"src\"]\n"),
    concat!("[naming.banned_subwords]\n", "buf = \"   \"\n"),
    concat!("[naming.banned_subwords]\n", "buf = \"buffer or scratch\"\n"),
    concat!("[naming.banned_subwords]\n", "buf = \"my-buffer\"\n"),
    concat!("[naming.banned_subwords]\n", "buf = []\n"),
    concat!("[naming.banned_subwords]\n", "buf = [\"buffer\"]\n"),
    concat!("[naming.banned_subwords]\n", "ws = [\"websocket\", \"websocket\"]\n"),
    concat!("[naming.banned_subwords]\n", "ws = [\"websocket\", \"web socket\"]\n"),
    concat!("[naming.banned_subwords]\n", "BadKey = \"value\"\n"),
    concat!("[naming.banned_subwords]\n", "\"\" = \"value\"\n"),
    concat!("[naming.banned_subwords]\n", "buf = \"raw_buf\"\n"),
    concat!("[naming.banned_subwords]\n", "buf = \"scratch\"\n", "cfg = \"buf\"\n"),
  ];
  for snippet in invalid_policies {
    let raw = format!("{BASE_POLICY}\n{snippet}");
    let error = parse_config(&raw, None).unwrap_err();
    assert!(matches!(error, TarskiError::Parse { .. }), "expected Parse error for {snippet}");
  }

  let root_with_dir_alias =
    format!("{BASE_POLICY}\n[naming.banned_subwords]\ndirectory = \"dir\"\n");
  let project_path = RepoPath::new("project.toml");
  for bad_project in [
    "[[naming.scoped]]\nbanned_subwords = { dir = \"direction\" }\npaths = []\n",
    "[[naming.scoped]]\nbanned_subwords = {}\npaths = [\"crates/**\"]\n",
    "[[naming.scoped]]\nbanned_subwords = { dir = \" \" }\npaths = [\"crates/**\"]\n",
    // Root bans `directory -> dir`, so banning `dir -> direction` without remapping `directory`
    // creates a contradictory ping-pong diagnostic.
    "[[naming.scoped]]\nbanned_subwords = { dir = \"direction\" }\npaths = [\"crates/**\"]\n",
    "[[naming.scoped]]\nbanned_subwords = { dir = \"my_dir\", directory = \"direction\" }\npaths = [\"crates/**\"]\n",
  ] {
    let error = parse_config(&root_with_dir_alias, Some((&project_path, bad_project))).unwrap_err();
    assert!(matches!(error, TarskiError::Parse { .. }), "expected Parse error for {bad_project}");
  }
}
