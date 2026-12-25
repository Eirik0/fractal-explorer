use std::path::Path;

use tarski_core::diagnostics::{ByteSpan, Diagnostic, RepoPath, TextEdit};
use tarski_core::vfs::RepoVfs;

use super::{
  LSP_DIAGNOSTIC_SOURCE,
  LspPosition,
  LspRange,
  WorkspaceSession,
  apply_content_change,
  byte_offset_to_utf16_position,
  diagnostic_to_lsp,
  minimal_diff_text_edit,
  ranges_intersect,
  text_edit_to_lsp,
  utf16_position_to_byte_offset,
};

const MINIMAL_POLICY: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
waivers_path = \"tarski_waivers.toml\"
";

#[test]
fn utf8_and_utf16_positions_round_trip_across_ascii_bmp_and_surrogate_pairs() {
  let source = "let a = 1;\nlet 🚀 = \"é\";\nend";
  for (byte_index, character) in source.char_indices() {
    let position = byte_offset_to_utf16_position(source, byte_index);
    let back = utf16_position_to_byte_offset(source, position);
    assert_eq!(back, byte_index, "mismatch at char {character:?} (byte {byte_index})");
  }
  let rocket_start = source.find('🚀').unwrap();
  let after_rocket = rocket_start + '🚀'.len_utf8();
  let position_before = byte_offset_to_utf16_position(source, rocket_start);
  let position_after = byte_offset_to_utf16_position(source, after_rocket);
  assert_eq!(position_before, LspPosition { line: 1, character: 4 });
  assert_eq!(position_after, LspPosition { line: 1, character: 6 });

  let crlf = "ab🚀\r\ncd\r\n";
  let cr_offset = crlf.find('\r').unwrap();
  assert_eq!(utf16_position_to_byte_offset(crlf, LspPosition { line: 0, character: 4 }), cr_offset);
  assert_eq!(
    utf16_position_to_byte_offset(crlf, LspPosition { line: 0, character: u32::MAX }),
    cr_offset
  );
  assert_eq!(
    utf16_position_to_byte_offset(crlf, LspPosition { line: 1, character: 0 }),
    cr_offset + 2
  );
}

#[test]
fn text_edit_and_diagnostic_decouple_highlight_span_from_fix_edits() {
  let source = "fn alpha() {}\nfn beta() {}\n";
  let sample_path = RepoPath::new("src/sample.rs");
  let other_path = RepoPath::new("src/other.rs");
  let beta_start = source.find("beta").unwrap();
  let edit = TextEdit::new(&sample_path, beta_start, beta_start + 4, "gamma");
  let lsp_edit = text_edit_to_lsp(source, &edit);
  assert_eq!(lsp_edit.range.start, LspPosition { line: 1, character: 3 });
  assert_eq!(lsp_edit.range.end, LspPosition { line: 1, character: 7 });
  assert_eq!(lsp_edit.new_text, "gamma");

  let cross_file_edit = TextEdit::new(&other_path, 20, 25, "ignored");
  let no_span =
    Diagnostic::error(&sample_path, 2, "sample-rule", "fix name").with_edit(cross_file_edit);
  let no_span_lsp = diagnostic_to_lsp(Some(source), &no_span);
  assert_eq!(no_span_lsp.source, LSP_DIAGNOSTIC_SOURCE);
  assert_eq!(no_span_lsp.range.start, LspPosition { line: 1, character: 0 });
  assert_eq!(no_span_lsp.range.end, LspPosition { line: 1, character: 0 });

  let spanned = Diagnostic::error(&sample_path, 2, "sample-rule", "fix name")
    .with_span(ByteSpan::new(beta_start, beta_start + 4))
    .with_edit(TextEdit::new(&sample_path, 0, 0, "// header\n"));
  let spanned_lsp = diagnostic_to_lsp(Some(source), &spanned);
  assert_eq!(spanned_lsp.range.start, LspPosition { line: 1, character: 3 });
  assert_eq!(spanned_lsp.range.end, LspPosition { line: 1, character: 7 });
  let encoded = serde_json::to_string(&spanned_lsp).unwrap();
  assert!(encoded.contains("\"sample-rule\""));
}

#[test]
fn minimal_diff_incremental_change_and_range_intersection_preserve_multi_byte_utf8() {
  assert_eq!(minimal_diff_text_edit("same", "same"), None);
  let diff = minimal_diff_text_edit("header\n€a\nfooter\n", "header\n£a\nfooter\n").unwrap();
  assert_eq!(diff.new_text, "£");
  let patched = apply_content_change("header\n€a\nfooter\n", Some(diff.range), &diff.new_text);
  assert_eq!(patched, "header\n£a\nfooter\n");
  assert_eq!(apply_content_change("old", None, "replaced"), "replaced");

  let zero_line = LspRange {
    start: LspPosition { line: 3, character: 0 },
    end: LspPosition { line: 3, character: 0 },
  };
  let cursor_mid = LspRange {
    start: LspPosition { line: 3, character: 9 },
    end: LspPosition { line: 3, character: 9 },
  };
  assert!(ranges_intersect(cursor_mid, zero_line));
}

fn sample_base_vfs() -> RepoVfs {
  RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    (
      "tarski_waivers.toml",
      "[entries]\n\"src/other.rs\" = [\"rust-mod-cycle\"]\n\"src/waived.rs\" = [\"comment-hygiene\"]\n",
    ),
    (
      "docs/proofs/math_01_demo.md",
      "# Demo\n\n## Alpha Bound\n\n**Symbols:** `alpha` in `src/sample.rs`.\n\nBody.\n",
    ),
    ("src/untouched_dirty.rs", "// TODO: unrelated file\npub fn dirty() {}\n"),
    (
      "src/sample.rs",
      "/// Alpha.\n///\n/// `proof-ref: math_01#alpha-bound`\npub fn alpha() -> u32 {\n  1\n}\n",
    ),
    ("src/sample_test.rs", "#[test]\nfn sample_ok() {\n  assert_eq!(1, 1);\n}\n"),
    ("src/waived.rs", "// TODO: waived\npub fn waived() {}\n"),
    ("src/waived_test.rs", "#[test]\nfn waived_ok() {\n  assert_eq!(1, 1);\n}\n"),
  ])
}

#[test]
fn workspace_session_analyzes_fixes_and_resolves_proof_links_with_cached_policy() {
  let base = sample_base_vfs();
  let mut session = WorkspaceSession::from_vfs_resilient(base.clone());
  let sample_path = RepoPath::new("src/sample.rs");
  let waived_path = RepoPath::new("src/waived.rs");
  let tarski_path = RepoPath::new("tarski.toml");
  let proof_path = RepoPath::new("docs/proofs/math_01_demo.md");
  assert!(session.base_vfs().find_file("src/sample.rs").is_some());

  let clean = session
    .analyze_open_document_full(
      &sample_path,
      "/// Alpha.\n///\n/// `proof-ref: math_01#alpha-bound`\npub fn alpha() -> u32 {\n  1\n}\n",
    )
    .unwrap()
    .lsp_diagnostics;
  assert!(clean.is_empty(), "expected zero diagnostics: {clean:?}");

  let links = session
    .resolve_document_links(
      Path::new(r"C:\repo"),
      &sample_path,
      "/// Alpha.\n///\n/// `proof-ref: math_01#alpha-bound`\npub fn alpha() -> u32 {\n  1\n}\n",
    )
    .unwrap();
  assert_eq!(links.len(), 1);
  assert_eq!(links[0].target, "file:///C:/repo/docs/proofs/math_01_demo.md#L3");

  let fix_edit = session
    .compute_fix_all_edit(
      &sample_path,
      "#[derive(Serialize, Clone)]\npub struct Item;\npub fn alpha() -> u32 {\n  1\n}\n",
    )
    .unwrap()
    .expect("should produce fix-all edit");
  let fixed = apply_content_change(
    "#[derive(Serialize, Clone)]\npub struct Item;\npub fn alpha() -> u32 {\n  1\n}\n",
    Some(fix_edit.range),
    &fix_edit.new_text,
  );
  assert_eq!(
    fixed,
    "#[derive(Clone, Serialize)]\npub struct Item;\n\npub fn alpha() -> u32 {\n  1\n}\n"
  );

  let waived = session
    .analyze_open_document_full(&waived_path, "// TODO: waived\npub fn waived() {}\n")
    .unwrap()
    .lsp_diagnostics;
  assert!(waived.is_empty(), "{waived:?}");

  let dirty = session
    .analyze_open_document_full(&sample_path, "// TODO: remove\npub fn alpha() -> u32 {\n  1\n}\n")
    .unwrap()
    .lsp_diagnostics;
  assert!(dirty.iter().any(|d| d.code == "comment-hygiene"), "{dirty:?}");

  let unsorted_manifest = session
    .analyze_open_document_full(
      &tarski_path,
      "[general]\nagents_md_hard_max_bytes = 22000\nagents_md_path = \"AGENTS.md\"\nagents_md_soft_max_bytes = 15000\nmax_dir_stems = 12\nmax_doc_fence_columns = 100\nwaivers_path = \"tarski_waivers.toml\"\n\n[[thresholds]]\nfile = \"z.toml\"\nformat = \"toml\"\nkeys = [\"k\"]\n\n[[thresholds]]\nfile = \"a.toml\"\nformat = \"toml\"\nkeys = [\"k\"]\n",
    )
    .unwrap()
    .lsp_diagnostics;
  assert!(unsorted_manifest.iter().any(|d| d.code == "config-sorted"), "{unsorted_manifest:?}");

  let broken_proof = session
    .analyze_open_document_full(
      &proof_path,
      "# Demo\n\n## Broken Binding\n\n**Symbols:** `nonexistent_fn` in `src/sample.rs`.\n\nBody.\n",
    )
    .unwrap()
    .lsp_diagnostics;
  assert!(broken_proof.iter().any(|d| d.code == "proof-symbol-parity"), "{broken_proof:?}");

  session.update_base_vfs_resilient(base);
  assert!(session.base_vfs().find_file("src/waived.rs").is_some());
}

#[test]
fn from_vfs_resilient_isolates_manifest_parse_errors_without_unfiltered_spillover() {
  let broken_base = RepoVfs::from_utf8_memory([
    ("tarski.toml", "[general\nbroken = "),
    ("tarski_waivers.toml", "[entries]\n\"src/waived.rs\" = [\"comment-hygiene\"]\n"),
    ("src/waived.rs", "// TODO: waived\npub fn waived() {}\n"),
    ("src/waived_test.rs", "#[test]\nfn waived_ok() {\n  assert_eq!(1, 1);\n}\n"),
  ]);
  let degraded = WorkspaceSession::from_vfs_resilient(broken_base);
  degraded
    .analyze_open_document_full(&RepoPath::new("tarski.toml"), "[general\nbroken = ")
    .unwrap_err();
  assert!(
    degraded
      .analyze_open_document_full(
        &RepoPath::new("src/waived.rs"),
        "// TODO: waived\npub fn waived() {}\n",
      )
      .unwrap()
      .lsp_diagnostics
      .is_empty(),
    "degraded manifest state must not emit un-waived false positives on non-manifest buffers"
  );
}

#[test]
fn derives_config_watch_globs_and_patches_tracked_files_without_disk_reload() {
  let standalone = sample_base_vfs()
    .with_overlay(
      &RepoPath::new("tarski.toml"),
      format!(
        "{MINIMAL_POLICY}\n[framework_topology]\nchecked_dir_roots = [\".agents/skills\", \"docs\", \"tools\"]\n"
      )
      .into_bytes(),
    )
    .with_overlay(&RepoPath::new("tools/dictionaries/custom.txt"), b"alpha\n".to_vec());
  let mut session = WorkspaceSession::from_vfs_resilient(standalone);
  let standalone_globs = session.watch_config().watch_globs;
  assert!(standalone_globs.contains(&"tarski.toml".to_owned()));
  assert!(standalone_globs.contains(&"tarski_waivers.toml".to_owned()));
  assert!(standalone_globs.contains(&"README.md".to_owned()));
  assert!(standalone_globs.contains(&".agents/**/*.md".to_owned()));
  assert!(standalone_globs.contains(&".clippy.toml".to_owned()));
  assert!(standalone_globs.contains(&".cspell.json".to_owned()));
  assert!(standalone_globs.contains(&"knip.json".to_owned()));
  assert!(standalone_globs.contains(&"docs/**/*.md".to_owned()));
  assert!(standalone_globs.contains(&"tools/dictionaries/*.txt".to_owned()));
  assert!(
    standalone_globs.iter().any(|g| g.starts_with("**/")),
    "standalone workspace without project.toml targets must watch workspace-wide sources: {standalone_globs:?}"
  );

  let project_manifest = "\
[topology]
checked_dir_roots = [\"crates\"]
production_tsconfigs = [\"web-ui/tsconfig.json\"]
zero_dep_npm_packages = [\"web-ui/package.json\"]

[[contracts]]
constants = [\"VERSION\"]
output = \"web-ui/src/protocol_api.ts\"
sources = [\"crates/state/src/wire.rs\"]
types = []

[[targets]]
id = \"web-ui\"
paths = [\"web-ui/**\"]
stratum = \"s1\"

[[targets]]
id = \"web-smoke\"
paths = [\"web-ui/tests/bundle_smoke/main_test.ts\"]
stratum = \"s2\"
";
  let with_project = session
    .base_vfs()
    .with_overlay(&RepoPath::new("project.toml"), project_manifest.as_bytes().to_vec());
  let project_session = WorkspaceSession::from_vfs_resilient(with_project);
  let project_globs = project_session.watch_config().watch_globs;
  assert!(project_globs.contains(&"README.md".to_owned()));
  assert!(project_globs.contains(&".agents/**/*.md".to_owned()));
  assert!(project_globs.contains(&"web-ui/package.json".to_owned()));
  assert!(project_globs.contains(&"web-ui/tsconfig.json".to_owned()));
  assert!(project_globs.contains(&"web-ui/src/protocol_api.ts".to_owned()));
  assert!(project_globs.contains(&"crates/state/src/wire.rs".to_owned()));
  assert!(project_globs.contains(&"web-ui/tests/bundle_smoke/main_test.ts".to_owned()));
  assert!(
    project_globs.iter().any(|g| g.starts_with("web-ui/**/{")),
    "expected [[targets]] tree watcher for web-ui/**: {project_globs:?}"
  );

  assert!(
    !session.patch_tracked_file(&RepoPath::new("src/untracked.rs"), b"pub fn x() {}\n".to_vec())
  );
  assert!(session.patch_tracked_file(
    &RepoPath::new("docs/proofs/math_01_demo.md"),
    b"# Demo\n\n## Beta Bound\n\n**Symbols:** `alpha` in `src/sample.rs`.\n\nBody.\n".to_vec(),
  ));
  let broken_ref = session
    .analyze_open_document_full(
      &RepoPath::new("src/sample.rs"),
      "/// Alpha.\n///\n/// `proof-ref: math_01#alpha-bound`\npub fn alpha() -> u32 {\n  1\n}\n",
    )
    .unwrap()
    .lsp_diagnostics;
  assert!(broken_ref.iter().any(|d| d.code == "proof-ref-anchor"), "{broken_ref:?}");
}

#[test]
fn dot_prefixed_manifest_paths_stay_canonical_for_live_lsp_reload() {
  let dotted_policy = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"./AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"./project.toml\"
waivers_path = \"./tarski_waivers.toml\"
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", dotted_policy),
    ("project.toml", "[topology]\nchecked_dir_roots = [\"crates\"]\n"),
    ("tarski_waivers.toml", "[entries]\n"),
  ]);
  let session = WorkspaceSession::from_vfs_resilient(vfs);
  let project_path = RepoPath::new("project.toml");
  let unsorted_project = "[topology]\nchecked_dir_roots = [\"tools\", \"crates\"]\n";
  let analyzed = session.analyze_open_document_full(&project_path, unsorted_project).unwrap();
  assert!(
    analyzed.lsp_diagnostics.iter().any(|d| d.code == "config-sorted"),
    "canonical RepoPath equality must trigger live manifest checks for ./project.toml: {:?}",
    analyzed.lsp_diagnostics
  );
  session
    .analyze_open_document_full(&RepoPath::new("tarski_waivers.toml"), "[entries\nbad")
    .unwrap_err();
}

fn expand_brace_glob(pattern: &str) -> Vec<String> {
  let Some(open) = pattern.find('{') else {
    return vec![pattern.to_owned()];
  };
  let Some(relative_close) = pattern[open + 1..].find('}') else {
    return vec![pattern.to_owned()];
  };
  let close = open + 1 + relative_close;
  let prefix = &pattern[..open];
  let suffix = &pattern[close + 1..];
  pattern[open + 1..close]
    .split(',')
    .flat_map(|alt| expand_brace_glob(&format!("{prefix}{alt}{suffix}")))
    .collect()
}

fn glob_matches_path(pattern: &str, path: &str) -> bool {
  expand_brace_glob(pattern).iter().any(|expanded| {
    let pattern_parts: Vec<&str> = expanded.split('/').filter(|s| !s.is_empty()).collect();
    let target_parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match_glob_segments(&pattern_parts, &target_parts)
  })
}

fn match_glob_segments(pattern: &[&str], path: &[&str]) -> bool {
  if pattern.is_empty() {
    return path.is_empty();
  }
  if pattern[0] == "**" {
    return match_glob_segments(&pattern[1..], path)
      || (!path.is_empty() && match_glob_segments(pattern, &path[1..]));
  }
  if path.is_empty() {
    return false;
  }
  match_segment_wildcard(pattern[0], path[0]) && match_glob_segments(&pattern[1..], &path[1..])
}

fn match_segment_wildcard(pattern: &str, text: &str) -> bool {
  let (p, t) = (pattern.as_bytes(), text.as_bytes());
  let (mut pi, mut ti) = (0usize, 0usize);
  let (mut star, mut matched) = (None, 0usize);
  while ti < t.len() {
    if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
      pi += 1;
      ti += 1;
    } else if pi < p.len() && p[pi] == b'*' {
      star = Some(pi);
      matched = ti;
      pi += 1;
    } else if let Some(s) = star {
      pi = s + 1;
      matched += 1;
      ti = matched;
    } else {
      return false;
    }
  }
  while pi < p.len() && p[pi] == b'*' {
    pi += 1;
  }
  pi == p.len()
}

fn watch_coverage_fixture_vfs() -> RepoVfs {
  let policy = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
waivers_path = \"tarski_waivers.toml\"

[framework_topology]
checked_dir_roots = [\".agents/skills\", \"docs\", \"tools\"]

[proofs]
dir = \"specs/invariants\"
prefix = \"spec-ref\"

[[thresholds]]
file = \".ruff.toml\"
format = \"toml\"
keys = [\"line-length\"]
";
  let project = "\
[topology]
allowed_suppression_paths = [\"web-ui/src/worker/transport.ts\"]
checked_dir_roots = [\"crates\", \"web-ui/src\"]
production_tsconfigs = [\"web-ui/tsconfig.json\"]
shell_entrypoints = [\"web-ui/src/main.ts\"]
zero_dep_npm_packages = [\"web-ui/package.json\"]

[[contracts]]
constants = [\"VERSION\"]
output = \"web-ui/src/protocol_api.ts\"
sources = [\"crates/state/src/wire.rs\"]
types = []

[[targets]]
cargo_manifest = \"crates/core/Cargo.toml\"
cargo_package = \"core\"
id = \"core\"
paths = [\"crates/core/**\"]
stratum = \"s1\"

[[targets]]
id = \"web-ui\"
paths = [\"web-ui/**\"]
stratum = \"s1\"

[[targets]]
id = \"web-smoke\"
paths = [\"web-ui/tests/smoke_test.ts\"]
stratum = \"s2\"
";
  RepoVfs::from_utf8_memory([
    ("tarski.toml", policy),
    ("project.toml", project),
    ("tarski_waivers.toml", "[entries]\n"),
    ("AGENTS.md", "See [broken](./missing.md).\n"),
    ("README.md", "See [broken](./missing.md).\n"),
    ("docs/style/guide.md", "See [broken](./missing.md).\n"),
    ("specs/invariants/net_01_proto.md", "# Proto\n\n## Rule\n\nBody.\n"),
    (".agents/skills/demo/SKILL.md", "See [broken](./missing.md).\n"),
    ("justfile", "check:\n  echo ok\n"),
    (
      ".clippy.toml",
      "[[disallowed-methods]]\npath = \"z::fn\"\n\n[[disallowed-methods]]\npath = \"a::fn\"\n",
    ),
    ("deny.toml", "[bans]\nskip = []\n"),
    (".cspell.json", "{\"dictionaries\": [\"b\", \"a\"]}\n"),
    (".oxlintrc.json", "{\"rules\": {\"b\": \"error\", \"a\": \"error\"}}\n"),
    ("knip.json", "{\"entry\": [\"web-ui/src/main.ts!\"]}\n"),
    ("mise.toml", "[tools]\n\"core:node\" = \"24.0\"\n"),
    (".github/ci.toml", "[env]\nNODE_VERSION = \"24.0.0\"\n"),
    (".github/workflows/release.yaml", "env:\n  NODE_VERSION: \"23.0.0\"\n"),
    ("rust-toolchain.toml", "[toolchain]\nchannel = \"stable\"\n"),
    ("Cargo.toml", "[workspace]\nmembers = [\"crates/core\"]\nexclude = []\n"),
    ("crates/core/Cargo.toml", "[package]\nname = \"core\"\nversion = \"0.1.0\"\n"),
    ("crates/core/src/lib.rs", "#[derive(Debug, Clone)]\npub struct Item;\n"),
    ("crates/state/src/wire.rs", "#[derive(Debug, Clone)]\npub struct Wire;\n"),
    ("web-ui/package.json", "{\"dependencies\":{\"bad\":\"1.0.0\"}}\n"),
    ("web-ui/tsconfig.json", "{\"include\":[\"src/**/*\"]}\n"),
    ("web-ui/src/main.ts", "// TODO: fix\nexport const x = 1;\n"),
    ("web-ui/src/style.css", "a { color: red !important; }\n"),
    ("web-ui/index.html", "<div>unclosed\n"),
    ("tools/script.py", "# TODO: fix\ndef run() -> int:\n  return 1\n"),
    ("web-ui/tests/smoke_test.ts", "// TODO: fix\nexport const s = 1;\n"),
  ])
}

#[test]
fn watch_globs_cover_every_file_category_inspected_by_check_file() {
  let vfs = watch_coverage_fixture_vfs();
  let session = WorkspaceSession::from_vfs_resilient(vfs.clone());
  let config = tarski_core::config::load_config_from_vfs(&vfs).expect("load config");
  let watch_config = session.watch_config();
  let globs = &watch_config.watch_globs;

  let must_watch_paths = [
    "tarski.toml",
    ".gitignore",
    "crates/core/.gitignore",
    "project.toml",
    "tarski_waivers.toml",
    ".ruff.toml",
    "AGENTS.md",
    "README.md",
    "docs/style/guide.md",
    "docs/proofs/math_01_demo.md",
    "specs/invariants/net_01_proto.md",
    ".agents/skills/demo/SKILL.md",
    "justfile",
    ".clippy.toml",
    "deny.toml",
    ".cspell.json",
    ".oxlintrc.json",
    "knip.json",
    "mise.toml",
    ".github/ci.toml",
    ".github/workflows/release.yaml",
    "rust-toolchain.toml",
    "Cargo.toml",
    "tools/dictionaries/new-domain.txt",
    "crates/core/Cargo.toml",
    "crates/core/src/lib.rs",
    "crates/state/src/wire.rs",
    "web-ui/package.json",
    "web-ui/tsconfig.json",
    "web-ui/src/protocol_api.ts",
    "web-ui/src/worker/transport.ts",
    "web-ui/src/main.ts",
    "web-ui/src/style.css",
    "web-ui/index.html",
    "tools/script.py",
    "web-ui/tests/smoke_test.ts",
  ];
  for path in must_watch_paths {
    assert!(
      globs.iter().any(|glob| glob_matches_path(glob, path)),
      "expected session.watch_config().watch_globs to cover '{path}'; globs={globs:?}"
    );
  }
  assert!(watch_config.ignored_dirs.contains(&"target"));

  for probe in [
    "AGENTS.md",
    "README.md",
    "docs/style/guide.md",
    ".agents/skills/demo/SKILL.md",
    ".clippy.toml",
    ".cspell.json",
    ".oxlintrc.json",
    "rust-toolchain.toml",
    "crates/core/src/lib.rs",
    "web-ui/package.json",
    "web-ui/src/style.css",
    "web-ui/index.html",
    "tools/script.py",
  ] {
    let diagnostics =
      tarski_core::check_file(&vfs, &config, &RepoPath::new(probe)).expect("check_file");
    assert!(!diagnostics.is_empty(), "expected check_file to inspect '{probe}'");
  }
}

#[test]
fn workspace_session_short_circuits_ignored_paths_without_overlaying_or_mutating_vfs() {
  let dirty_rust = "/// `proof-ref: math_01#alpha-bound`\n#[derive(Serialize, Clone)]\npub struct Item;\n// TODO: fix\n";
  let tracked_gen = RepoPath::new("generated/tracked.rs");
  let base = sample_base_vfs()
    .with_overlay(&RepoPath::new(".gitignore"), b"generated/\n*.gen.rs\n".to_vec())
    .with_overlay(&tracked_gen, dirty_rust.as_bytes().to_vec());
  let mut session = WorkspaceSession::from_vfs_resilient(base);
  let ignored_venv = RepoPath::new(".venv/Lib/site-packages/basedpyright/package.json");
  let ignored_gen = RepoPath::new("generated/dirty.rs");

  for path in [&ignored_venv, &ignored_gen] {
    assert!(session.is_ignored_path(path), "{path}");
    let analyzed = session.analyze_open_document_full(path, dirty_rust).unwrap();
    assert!(analyzed.raw_diagnostics.is_empty(), "{path}");
    assert!(analyzed.lsp_diagnostics.is_empty(), "{path}");
    assert_eq!(session.compute_fix_all_edit(path, dirty_rust).unwrap(), None);
    assert_eq!(
      session.resolve_document_links(Path::new(r"C:\repo"), path, dirty_rust).unwrap(),
      Vec::new()
    );
    assert!(!session.patch_tracked_file(path, dirty_rust.as_bytes().to_vec()));
    assert!(!session.base_vfs().is_file(path));
  }

  assert!(
    !session.is_ignored_path(&tracked_gen),
    "Git-tracked file already in base_vfs must remain checked despite matching .gitignore"
  );
  let tracked_analyzed = session.analyze_open_document_full(&tracked_gen, dirty_rust).unwrap();
  assert_ne!(tracked_analyzed.raw_diagnostics, Vec::new());
  assert!(session.patch_tracked_file(&tracked_gen, b"pub struct Clean;\n".to_vec()));

  assert!(session.requires_full_reload_on_save(&RepoPath::new(".gitignore"), "*.log\n"));
  assert!(session.requires_full_reload_on_save(&RepoPath::new("sub/.gitignore"), "*.log\n"));
  assert!(!session.requires_full_reload_on_save(&RepoPath::new(".venv/.gitignore"), "*.log\n"));
  assert!(session.requires_full_reload_on_save(
    &RepoPath::new("tarski.toml"),
    "[general]\nuse_gitignore = false\n"
  ));
  assert!(!session.requires_full_reload_on_save(&RepoPath::new("tarski.toml"), MINIMAL_POLICY));
  assert!(
    !session.requires_full_reload_on_save(&RepoPath::new("src/sample.rs"), "pub fn a() {}\n")
  );

  let disabled_policy = format!("{MINIMAL_POLICY}use_gitignore = false\n");
  let mut recovering = WorkspaceSession::from_vfs_resilient(
    sample_base_vfs()
      .with_overlay(&RepoPath::new("tarski.toml"), disabled_policy.as_bytes().to_vec()),
  );
  assert_eq!(recovering.ignore_matcher.policy(), tarski_core::vfs::IgnorePolicy::SkipGitignore);
  assert!(
    !recovering.requires_full_reload_on_save(&RepoPath::new(".gitignore"), "*.log\n"),
    "saving .gitignore under SkipGitignore must not force full workspace reload"
  );
  recovering.update_base_vfs_resilient(
    sample_base_vfs().with_overlay(&RepoPath::new("tarski.toml"), b"[general\nbroken = ".to_vec()),
  );
  assert_eq!(recovering.ignore_matcher.policy(), tarski_core::vfs::IgnorePolicy::RespectGitignore);
  assert!(
    recovering.requires_full_reload_on_save(&RepoPath::new("tarski.toml"), &disabled_policy),
    "recovering broken tarski.toml back to use_gitignore = false must trigger full reload"
  );
  assert!(!session.should_reload_on_watched_path(&ignored_venv));
  assert!(!session.should_reload_on_watched_path(&ignored_gen));
  assert!(session.should_reload_on_watched_path(&RepoPath::new("generated/.gitignore")));
  assert!(session.should_reload_on_watched_path(&RepoPath::new("tarski.toml")));
  assert!(session.should_reload_on_watched_path(&tracked_gen));
}
