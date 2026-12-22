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
baseline_path = \"tarski_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
";

#[test]
fn utf8_and_utf16_positions_round_trip_across_ascii_bmp_and_surrogate_pairs() {
  let src = "let a = 1;\nlet 🚀 = \"é\";\nend";
  for (byte_idx, ch) in src.char_indices() {
    let pos = byte_offset_to_utf16_position(src, byte_idx);
    let back = utf16_position_to_byte_offset(src, pos);
    assert_eq!(back, byte_idx, "mismatch at char {ch:?} (byte {byte_idx})");
  }
  let rocket_start = src.find('🚀').unwrap();
  let after_rocket = rocket_start + '🚀'.len_utf8();
  let pos_before = byte_offset_to_utf16_position(src, rocket_start);
  let pos_after = byte_offset_to_utf16_position(src, after_rocket);
  assert_eq!(pos_before, LspPosition { line: 1, character: 4 });
  assert_eq!(pos_after, LspPosition { line: 1, character: 6 });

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
  let src = "fn alpha() {}\nfn beta() {}\n";
  let sample_path = RepoPath::new("src/sample.rs");
  let other_path = RepoPath::new("src/other.rs");
  let beta_start = src.find("beta").unwrap();
  let edit = TextEdit::new(&sample_path, beta_start, beta_start + 4, "gamma");
  let lsp_edit = text_edit_to_lsp(src, &edit);
  assert_eq!(lsp_edit.range.start, LspPosition { line: 1, character: 3 });
  assert_eq!(lsp_edit.range.end, LspPosition { line: 1, character: 7 });
  assert_eq!(lsp_edit.new_text, "gamma");

  let cross_file_edit = TextEdit::new(&other_path, 20, 25, "ignored");
  let no_span =
    Diagnostic::error(&sample_path, 2, "sample-rule", "fix name").with_edit(cross_file_edit);
  let no_span_lsp = diagnostic_to_lsp(Some(src), &no_span);
  assert_eq!(no_span_lsp.source, LSP_DIAGNOSTIC_SOURCE);
  assert_eq!(no_span_lsp.range.start, LspPosition { line: 1, character: 0 });
  assert_eq!(no_span_lsp.range.end, LspPosition { line: 1, character: 0 });

  let spanned = Diagnostic::error(&sample_path, 2, "sample-rule", "fix name")
    .with_span(ByteSpan::new(beta_start, beta_start + 4))
    .with_edit(TextEdit::new(&sample_path, 0, 0, "// header\n"));
  let spanned_lsp = diagnostic_to_lsp(Some(src), &spanned);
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
      "[general]\nagents_md_hard_max_bytes = 22000\nagents_md_path = \"AGENTS.md\"\nagents_md_soft_max_bytes = 15000\nbaseline_path = \"tarski_waivers.toml\"\nmax_directory_stems = 12\nmax_doc_fence_columns = 100\n\n[[thresholds]]\nfile = \"z.toml\"\nformat = \"toml\"\nkeys = [\"k\"]\n\n[[thresholds]]\nfile = \"a.toml\"\nformat = \"toml\"\nkeys = [\"k\"]\n",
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
  let standalone_globs = session.watch_globs();
  assert!(standalone_globs.contains(&"tarski.toml".to_owned()));
  assert!(standalone_globs.contains(&"tarski_waivers.toml".to_owned()));
  assert!(standalone_globs.contains(&"README.md".to_owned()));
  assert!(standalone_globs.contains(&".agents/**/*.md".to_owned()));
  assert!(standalone_globs.contains(&".clippy.toml".to_owned()));
  assert!(standalone_globs.contains(&".cspell.json".to_owned()));
  assert!(standalone_globs.contains(&"knip.json".to_owned()));
  assert!(standalone_globs.contains(&"docs/proofs/**/*.md".to_owned()));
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
constants = [\"VER\"]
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
  let project_globs = project_session.watch_globs();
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
baseline_path = \"./tarski_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"./project.toml\"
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
