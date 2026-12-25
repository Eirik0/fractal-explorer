use std::collections::{BTreeMap, BTreeSet};

use super::config::load_config_from_vfs;
use super::diagnostics::RepoPath;
use super::vfs::{IgnoreMatcher, IgnorePolicy, RepoVfs};
use super::{
  CheckDomain,
  check_file,
  check_vfs,
  check_vfs_domains,
  check_vfs_raw,
  fix_file_in_vfs,
  fix_vfs_domains,
  resolve_proof_links_in_file,
  watched_inputs,
};

const MINIMAL_POLICY: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
max_file_lines = 10
waivers_path = \"tarski_waivers.toml\"
";

#[test]
fn check_vfs_runs_in_memory_without_disk_io() {
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    ("src/sample.rs", "pub fn alpha() -> u32 {\n  1\n}\n"),
    ("src/sample_test.rs", "#[test]\nfn alpha_works() {\n  assert_eq!(1, 1);\n}\n"),
  ]);
  let diagnostics = check_vfs(&vfs).unwrap();
  assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
}

#[test]
fn check_file_scopes_diagnostics_to_target_file_without_scanning_unrelated_files() {
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    ("src/dirty_neighbor.rs", "// TODO: unrelated neighbor violation\npub fn neighbor() {}\n"),
    ("src/BadName.rs", "// TODO: local violation\npub fn target() {}\n"),
  ]);
  let config = load_config_from_vfs(&vfs).unwrap();
  let diagnostics = check_file(&vfs, &config, &RepoPath::new("./src\\BadName.rs")).unwrap();
  assert!(diagnostics.iter().all(|d| d.file.as_str() == "src/BadName.rs"), "{diagnostics:?}");
  assert!(diagnostics.iter().any(|d| d.rule == "filename-snake-case"), "{diagnostics:?}");
  assert!(diagnostics.iter().any(|d| d.rule == "comment-hygiene"), "{diagnostics:?}");

  let missing = check_file(&vfs, &config, &RepoPath::new("src/nonexistent.rs")).unwrap();
  assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn check_file_runs_single_file_config_sort_prop_test_and_proof_symbol_rules() {
  let unsorted_policy = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
waivers_path = \"tarski_waivers.toml\"

[[thresholds]]
file = \"z.toml\"
format = \"toml\"
keys = [\"k\"]

[[thresholds]]
file = \"a.toml\"
format = \"toml\"
keys = [\"k\"]
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", unsorted_policy),
    ("src/sample.rs", "pub fn alpha() -> u32 {\n  1\n}\n"),
    (
      "src/sample_test.rs",
      "use proptest::prelude::*;\nproptest! {\n  #[test]\n  fn unbounded_prop(x in 0_u32..10) {\n    prop_assert!(x < 10);\n  }\n}\n",
    ),
    (
      "docs/proofs/math_01_demo.md",
      "# Demo\n\n## Broken Symbol Theorem\n\n**Symbols:** `missing_symbol` in `src/sample.rs`.\n\nProof.\n",
    ),
  ]);
  let config = load_config_from_vfs(&vfs).unwrap();

  let config_diagnostics = check_file(&vfs, &config, &RepoPath::new("tarski.toml")).unwrap();
  assert!(config_diagnostics.iter().any(|d| d.rule == "config-sorted"), "{config_diagnostics:?}");

  let prop_diagnostics = check_file(&vfs, &config, &RepoPath::new("src/sample_test.rs")).unwrap();
  assert!(prop_diagnostics.iter().any(|d| d.rule == "prop-case-bound"), "{prop_diagnostics:?}");

  let proof_diagnostics =
    check_file(&vfs, &config, &RepoPath::new("docs/proofs/math_01_demo.md")).unwrap();
  assert!(
    proof_diagnostics.iter().any(|d| d.rule == "proof-symbol-parity"),
    "{proof_diagnostics:?}"
  );
}

#[test]
fn check_file_and_check_vfs_emit_css_diagnostics_with_spans() {
  let css_source = ".btn { color: var(--missing) !important; }\n";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    ("ui/tokens.css", ":root { --accent: #fff; }\n"),
    ("ui/app.css", css_source),
  ]);
  let config = load_config_from_vfs(&vfs).unwrap();

  let file_diagnostics = check_file(&vfs, &config, &RepoPath::new("ui/app.css")).unwrap();
  assert!(
    file_diagnostics.iter().any(|d| d.rule == "css-no-important" && d.span.is_some()),
    "{file_diagnostics:?}"
  );
  assert!(
    file_diagnostics.iter().any(|d| d.rule == "css-var-parity" && d.span.is_some()),
    "{file_diagnostics:?}"
  );

  let vfs_diagnostics = check_vfs(&vfs).unwrap();
  assert!(
    vfs_diagnostics.iter().any(|d| d.file.as_str() == "ui/app.css" && d.rule == "css-no-important")
  );
  assert!(
    vfs_diagnostics.iter().any(|d| d.file.as_str() == "ui/app.css" && d.rule == "css-var-parity")
  );
}

#[test]
fn check_file_and_check_vfs_emit_html_diagnostics_with_spans() {
  let html_source = "<!doctype html>\n<html lang=\"en\"><head><title>T</title></head><body><main><button type=\"button\" data-tab-target=\"#ghost\">Go</button></main></body></html>\n";
  let vfs =
    RepoVfs::from_utf8_memory([("tarski.toml", MINIMAL_POLICY), ("ui/index.html", html_source)]);
  let config = load_config_from_vfs(&vfs).unwrap();

  let file_diagnostics = check_file(&vfs, &config, &RepoPath::new("ui/index.html")).unwrap();
  assert!(
    file_diagnostics.iter().any(|d| d.rule == "html-tab-target-parity" && d.span.is_some()),
    "{file_diagnostics:?}"
  );

  let vfs_diagnostics = check_vfs(&vfs).unwrap();
  assert!(
    vfs_diagnostics
      .iter()
      .any(|d| d.file.as_str() == "ui/index.html" && d.rule == "html-tab-target-parity")
  );
}

#[test]
fn check_file_and_check_vfs_emit_ts_and_python_ast_diagnostics_with_spans() {
  let ts_source = "export class Demo {\n  private secret = 1;\n  constructor() {}\n}\n";
  let py_source = "def _helper() -> int:\n  return 1\n\ndef entry() -> int:\n  return _helper()\n";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    ("ui/demo.ts", ts_source),
    ("tools/demo.py", py_source),
  ]);
  let config = load_config_from_vfs(&vfs).unwrap();

  let file_diagnostics = check_file(&vfs, &config, &RepoPath::new("ui/demo.ts")).unwrap();
  assert!(
    file_diagnostics.iter().any(|d| d.rule == "ts-class-encapsulation" && d.span.is_some()),
    "{file_diagnostics:?}"
  );
  assert!(
    file_diagnostics.iter().any(|d| d.rule == "ts-declaration-spacing" && d.span.is_some()),
    "{file_diagnostics:?}"
  );

  let py_file_diagnostics = check_file(&vfs, &config, &RepoPath::new("tools/demo.py")).unwrap();
  assert!(
    py_file_diagnostics.iter().any(|d| d.rule == "py-public-first" && d.span.is_some()),
    "{py_file_diagnostics:?}"
  );
  assert!(
    py_file_diagnostics.iter().any(|d| d.rule == "colocated-test"),
    "{py_file_diagnostics:?}"
  );

  let vfs_diagnostics = check_vfs(&vfs).unwrap();
  assert!(
    vfs_diagnostics
      .iter()
      .any(|d| d.file.as_str() == "ui/demo.ts" && d.rule == "ts-class-encapsulation")
  );
  assert!(
    vfs_diagnostics
      .iter()
      .any(|d| d.file.as_str() == "tools/demo.py" && d.rule == "py-public-first")
  );
  assert!(
    vfs_diagnostics
      .iter()
      .any(|d| d.file.as_str() == "tools/demo.py" && d.rule == "colocated-test")
  );
}

#[test]
fn check_vfs_domains_isolates_selected_domains_without_cross_leaks() {
  let wide_md = concat!(
    "See proof-ref: math_01#missing-md\n\n```rust\n",
    "let line = \"0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789\";\n",
    "```\n",
  );
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    ("docs/guide.md", wide_md),
    ("src/BadName.rs", "// TODO: rust comment\n// proof-ref: math_01#missing-rs\npub fn x() {}\n"),
    ("ui/a.css", ".x { color: white !important; }\n"),
    ("ui/index.html", "<div>no doctype</div>\n"),
    (
      "ui/demo.ts",
      "// proof-ref: math_01#missing-ts\nexport class Demo {\n  private secret = 1;\n  constructor() {}\n}\n",
    ),
    (
      "tools/demo.py",
      "# proof-ref: math_01#missing-py\ndef _helper() -> None:\n  pass\n\ndef entry() -> None:\n  _helper()\n",
    ),
  ]);
  let config = load_config_from_vfs(&vfs).unwrap();

  let topology_only =
    check_vfs_domains(&vfs, &config, &BTreeSet::from([CheckDomain::Topology])).unwrap();
  assert!(topology_only.iter().any(|d| d.rule == "filename-snake-case"), "{topology_only:?}");
  assert!(topology_only.iter().any(|d| d.rule == "md-fence-width"), "{topology_only:?}");
  assert!(!topology_only.iter().any(|d| d.rule == "proof-ref-anchor"), "{topology_only:?}");

  let proofs_only =
    check_vfs_domains(&vfs, &config, &BTreeSet::from([CheckDomain::Proofs])).unwrap();
  assert!(proofs_only.iter().all(|d| d.rule == "proof-ref-anchor"), "{proofs_only:?}");
  assert!(proofs_only.iter().any(|d| d.file.as_str() == "src/BadName.rs"), "{proofs_only:?}");
  assert!(proofs_only.iter().any(|d| d.file.as_str() == "ui/demo.ts"), "{proofs_only:?}");
  assert!(proofs_only.iter().any(|d| d.file.as_str() == "tools/demo.py"), "{proofs_only:?}");
  assert!(proofs_only.iter().any(|d| d.file.as_str() == "docs/guide.md"), "{proofs_only:?}");

  let rust_only = check_vfs_domains(&vfs, &config, &BTreeSet::from([CheckDomain::Rust])).unwrap();
  assert!(rust_only.iter().any(|d| d.rule == "comment-hygiene"), "{rust_only:?}");
  assert!(rust_only.iter().all(|d| d.file.as_str() == "src/BadName.rs"), "{rust_only:?}");
  assert!(!rust_only.iter().any(|d| d.rule == "proof-ref-anchor"), "{rust_only:?}");

  let css_only = check_vfs_domains(&vfs, &config, &BTreeSet::from([CheckDomain::Css])).unwrap();
  assert!(css_only.iter().any(|d| d.rule == "css-no-important"), "{css_only:?}");
  assert!(css_only.iter().all(|d| d.file.as_str() == "ui/a.css"), "{css_only:?}");

  let html_only = check_vfs_domains(&vfs, &config, &BTreeSet::from([CheckDomain::Html])).unwrap();
  assert!(html_only.iter().any(|d| d.rule == "html-doctype"), "{html_only:?}");
  assert!(html_only.iter().all(|d| d.file.as_str() == "ui/index.html"), "{html_only:?}");

  let ts_only = check_vfs_domains(&vfs, &config, &BTreeSet::from([CheckDomain::Ts])).unwrap();
  assert!(ts_only.iter().any(|d| d.rule == "ts-class-encapsulation"), "{ts_only:?}");
  assert!(ts_only.iter().all(|d| d.file.as_str() == "ui/demo.ts"), "{ts_only:?}");
  assert!(!ts_only.iter().any(|d| d.rule == "proof-ref-anchor"), "{ts_only:?}");

  let py_only = check_vfs_domains(&vfs, &config, &BTreeSet::from([CheckDomain::Python])).unwrap();
  assert!(py_only.iter().any(|d| d.rule == "py-public-first"), "{py_only:?}");
  assert!(py_only.iter().all(|d| d.file.as_str() == "tools/demo.py"), "{py_only:?}");
  assert!(!py_only.iter().any(|d| d.rule == "proof-ref-anchor"), "{py_only:?}");

  let mut partitioned = Vec::new();
  for domain in CheckDomain::ALL {
    partitioned.extend(check_vfs_domains(&vfs, &config, &BTreeSet::from([domain])).unwrap());
  }
  partitioned.sort();
  let mut full = check_vfs_raw(&vfs, &config).unwrap();
  full.sort();
  assert_eq!(partitioned, full);
}

#[test]
fn fix_vfs_domains_and_fix_file_in_vfs_no_op_cleanly_when_already_compliant() {
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    ("src/sample.rs", "pub fn alpha() -> u32 {\n  1\n}\n"),
    ("src/sample_test.rs", "#[test]\nfn alpha_works() {\n  assert_eq!(1, 1);\n}\n"),
  ]);
  let config = load_config_from_vfs(&vfs).unwrap();
  let waivers = BTreeMap::new();

  let report = fix_vfs_domains(&vfs, &config, &CheckDomain::all_set(), &waivers).unwrap();
  assert!(report.updated_files.is_empty());
  assert_eq!(report.remaining_diagnostics, Vec::new());
  assert_eq!(report.passes, 0);

  let (fixed_source, rem) =
    fix_file_in_vfs(&vfs, &config, &RepoPath::new("src/sample.rs"), &waivers).unwrap();
  assert_eq!(fixed_source, "pub fn alpha() -> u32 {\n  1\n}\n");
  assert_eq!(rem, Vec::new());
}

#[test]
fn diagnostics_and_edits_share_vfs_repo_path_arc_across_analyzers() {
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    ("src/sample.rs", "#[derive(Serialize, Clone)]\npub struct Item;\n"),
    ("ui/demo.ts", "export class Demo {\n  private secret = 1;\n  constructor() {}\n}\n"),
    (
      "tools/demo.py",
      "def _helper() -> int:\n  return 1\n\ndef entry() -> int:\n  return _helper()\n",
    ),
    ("ui/app.css", ".btn { color: #fff; position: relative; }\n"),
    (
      "ui/index.html",
      "<!doctype html>\n<html lang=\"en\"><head><title>T</title></head><body><main><button type=\"button\" class=\"a\">Ok</button></main></body></html>\n",
    ),
    (".cspell.json", "{\"dictionaries\": [\"z\", \"a\"]}\n"),
    ("tools/dictionaries/demo.txt", "zebra\nalpha\n"),
  ]);
  let config = load_config_from_vfs(&vfs).unwrap();
  let diagnostics = check_vfs_raw(&vfs, &config).unwrap();

  let mut checked_files = BTreeSet::new();
  for diagnostic in &diagnostics {
    if let Some(vfs_path) = vfs.find_file(diagnostic.file.as_str()) {
      assert!(
        diagnostic.file.ptr_eq(vfs_path),
        "diagnostic `{}` for `{}` allocated a fresh RepoPath instead of cloning VFS Arc",
        diagnostic.rule,
        diagnostic.file
      );
      for edit in &diagnostic.edits {
        assert!(
          edit.path.ptr_eq(vfs_path),
          "edit for `{}` (`{}`) allocated a fresh RepoPath instead of cloning VFS Arc",
          diagnostic.rule,
          edit.path
        );
      }
      checked_files.insert(vfs_path.as_str());
    }
  }
  for expected in [
    "src/sample.rs",
    "ui/demo.ts",
    "tools/demo.py",
    "ui/app.css",
    "ui/index.html",
    ".cspell.json",
    "tools/dictionaries/demo.txt",
  ] {
    assert!(checked_files.contains(expected), "missing ptr_eq check for `{expected}`");
  }
}

#[test]
fn check_file_and_check_vfs_enforce_identifier_subword_across_filenames_and_all_languages() {
  let policy = format!(
    "{MINIMAL_POLICY}\n[naming]\nallowed_compounds = [\"cfg_test\", \"tmp_path\"]\n\n[naming.banned_subwords]\nbuf = \"buffer\"\ncfg = \"config\"\n"
  );
  let project = "\
[[naming.scoped]]
banned_subwords = { dir = \"direction\" }
exclude_paths = [\"**/build.config.ts\"]
paths = [\"crates/core/**\"]
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", policy.as_str()),
    ("project.toml", project),
    (
      "crates/core/src/bad_buf.rs",
      "pub fn light_dir() -> u32 {\n  let raw_cfg = 1;\n  raw_cfg\n}\n",
    ),
    ("crates/core/src/bad_buf_test.rs", "#[test]\nfn light_dir_works() {}\n"),
    ("crates/core/src/ambient.d.ts", "export declare const rawBuf: number;\n"),
    ("crates/core/build.config.ts", "export const outDir = \"dist\";\n"),
    ("ui/src/view.ts", "export function readBuf(): number {\n  return 1;\n}\n"),
    ("ui/src/view_test.ts", "export const ok = 1;\n"),
    ("tools/check.py", "def read_cfg(tmp_path: str) -> str:\n  return tmp_path\n"),
    ("tools/check_test.py", "def test_ok() -> None:\n  pass\n"),
    ("tools/bad_test_module.py", "X = 1\n"),
    ("tools/prop_tests.rs", "pub const X: u32 = 1;\n"),
  ]);
  let config = load_config_from_vfs(&vfs).unwrap();

  let rust_file = check_file(&vfs, &config, &RepoPath::new("crates/core/src/bad_buf.rs")).unwrap();
  assert!(
    rust_file.iter().any(|d| d.rule == "identifier-subword" && d.message.contains("'buf'")),
    "expected filename subword diagnostic: {rust_file:?}"
  );
  assert!(
    rust_file.iter().any(|d| d.rule == "identifier-subword" && d.message.contains("'dir'")),
    "expected scoped dir diagnostic: {rust_file:?}"
  );
  assert!(
    rust_file.iter().any(|d| d.rule == "identifier-subword" && d.message.contains("'cfg'")),
    "expected root cfg diagnostic: {rust_file:?}"
  );

  let ambient = check_file(&vfs, &config, &RepoPath::new("crates/core/src/ambient.d.ts")).unwrap();
  assert!(!ambient.iter().any(|d| d.rule == "identifier-subword"), "{ambient:?}");

  let build = check_file(&vfs, &config, &RepoPath::new("crates/core/build.config.ts")).unwrap();
  assert!(!build.iter().any(|d| d.rule == "identifier-subword"), "{build:?}");

  let ts_file = check_file(&vfs, &config, &RepoPath::new("ui/src/view.ts")).unwrap();
  assert!(
    ts_file.iter().any(|d| d.rule == "identifier-subword" && d.message.contains("readBuf")),
    "{ts_file:?}"
  );

  let py_file = check_file(&vfs, &config, &RepoPath::new("tools/check.py")).unwrap();
  assert!(
    py_file.iter().any(|d| d.rule == "identifier-subword" && d.message.contains("read_cfg")),
    "{py_file:?}"
  );
  assert!(
    !py_file.iter().any(|d| d.message.contains("tmp_path")),
    "tmp_path compound must stay allowed: {py_file:?}"
  );

  let reserved_py = check_file(&vfs, &config, &RepoPath::new("tools/bad_test_module.py")).unwrap();
  assert!(
    reserved_py.iter().any(|d| d.rule == "filename-reserved-test-segment"),
    "{reserved_py:?}"
  );
  let reserved_rs = check_file(&vfs, &config, &RepoPath::new("tools/prop_tests.rs")).unwrap();
  assert!(
    reserved_rs.iter().any(|d| d.rule == "filename-reserved-test-segment"),
    "{reserved_rs:?}"
  );
}

#[test]
fn watched_inputs_includes_policy_threshold_and_contract_exact_files() {
  let project = "\
[[contracts]]
constants = [\"PAGE_BYTES\"]
manifest_constants = { STACK_BYTES = \"wasm.stack_size_bytes\" }
output = \"ui/src/abi_api.ts\"
sources = [\"crates/demo/src/abi.rs\"]
types = []
";
  let vfs = RepoVfs::from_utf8_memory([("tarski.toml", MINIMAL_POLICY), ("project.toml", project)]);
  let config = load_config_from_vfs(&vfs).unwrap();
  let watched = watched_inputs(&config);
  for expected in [
    "tarski.toml",
    "project.toml",
    "tarski_waivers.toml",
    "ui/src/abi_api.ts",
    "crates/demo/src/abi.rs",
  ] {
    assert!(
      watched.exact_files.contains(expected),
      "expected `{expected}` in watched exact_files: {:?}",
      watched.exact_files
    );
  }
  assert!(!watched.exact_files.contains(".gitignore"));
  assert!(watched.workspace_globs.contains("**/.gitignore"), "{:?}", watched.workspace_globs);

  let disabled_policy = format!("{MINIMAL_POLICY}use_gitignore = false\n");
  let disabled_vfs = RepoVfs::from_utf8_memory([("tarski.toml", disabled_policy.as_str())]);
  let disabled_config = load_config_from_vfs(&disabled_vfs).unwrap();
  let disabled_watched = watched_inputs(&disabled_config);
  assert!(!disabled_watched.exact_files.contains(".gitignore"));
  assert!(!disabled_watched.workspace_globs.contains("**/.gitignore"));
}

#[test]
fn single_file_entrypoints_match_check_vfs_raw_on_tracked_files_and_skip_absent_paths() {
  let dirty_rust = "/// `proof-ref: math_01#alpha`\n#[derive(Serialize, Clone)]\npub struct Item;\n// TODO: tracked\n";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    (".gitignore", "generated/\n*.gen.rs\n"),
    ("docs/proofs/math_01_demo.md", "# Demo\n\n## Alpha\n\nBody.\n"),
    ("generated/tracked.rs", dirty_rust),
  ]);
  let config = load_config_from_vfs(&vfs).unwrap();
  let waivers = BTreeMap::new();

  let matcher = IgnoreMatcher::from_vfs(&vfs, IgnorePolicy::RespectGitignore);
  let absent_ignored = RepoPath::new("generated/untracked.rs");
  assert!(matcher.is_ignored_in(&vfs, &absent_ignored));
  assert_eq!(check_file(&vfs, &config, &absent_ignored).unwrap(), Vec::new());
  assert_eq!(
    fix_file_in_vfs(&vfs, &config, &absent_ignored, &waivers).unwrap(),
    (String::new(), Vec::new())
  );
  assert_eq!(resolve_proof_links_in_file(&vfs, &config, &absent_ignored).unwrap(), Vec::new());

  let tracked_path = RepoPath::new("generated/tracked.rs");
  assert!(matcher.matches_rule(&tracked_path));
  assert!(!matcher.is_ignored_in(&vfs, &tracked_path));
  let file_diagnostics = check_file(&vfs, &config, &tracked_path).unwrap();
  let mut batch_diagnostics: Vec<_> = check_vfs_raw(&vfs, &config)
    .unwrap()
    .into_iter()
    .filter(|diagnostic| diagnostic.file == tracked_path)
    .collect();
  batch_diagnostics.sort();
  batch_diagnostics.dedup();
  assert!(!file_diagnostics.is_empty(), "tracked file in VFS must remain checked");
  assert_eq!(file_diagnostics, batch_diagnostics);
  assert_ne!(resolve_proof_links_in_file(&vfs, &config, &tracked_path).unwrap(), Vec::new());
  let (fixed_tracked, _) = fix_file_in_vfs(&vfs, &config, &tracked_path, &waivers).unwrap();
  assert!(fixed_tracked.contains("#[derive(Clone, Serialize)]"), "{fixed_tracked}");

  assert_eq!(
    crate::config::peek_ignore_policy("[general]\nuse_gitignore = false\n"),
    IgnorePolicy::SkipGitignore
  );
  assert_eq!(
    crate::config::peek_ignore_policy("[general]\nuse_gitignore = true\n"),
    IgnorePolicy::RespectGitignore
  );
  assert_eq!(
    crate::config::peek_ignore_policy("[general\nbroken = "),
    IgnorePolicy::RespectGitignore
  );
}
